//! 视频音频解析使用的 Cookie 与自定义请求头。
//!
//! 抖音、快手、小红书、微博、西瓜视频各自独立保存 Cookie 与请求头，互不影响；
//! 未配置时使用常用移动端请求头预设（iPhone Safari UA + 对应站点 Referer）。
//! 凭据独立保存在运行时数据目录（`video-parse-auth.json`），进程内缓存供
//! 分享链接解析、下载链接刷新与音频文件下载共用；不写入设置快照、任务记录
//! 或任何 API 响应，状态接口只返回长度、Cookie 键名与请求头名称。

use std::path::PathBuf;
use std::sync::RwLock;

use once_cell::sync::Lazy;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::platforms::qqmusic::login::{FileLoginStore, LoginCredentialStore};
use crate::platforms::Platform;

/// 可单独配置凭据的视频平台，顺序与前端展示一致。
pub const AUTH_PLATFORMS: [Platform; 5] = [
    Platform::Douyin,
    Platform::Kuaishou,
    Platform::Redbook,
    Platform::Weibo,
    Platform::Xigua,
];

const AUTH_PLATFORM_IDS: [&str; 5] = ["douyin", "kuaishou", "redbook", "weibo", "xigua"];
const AUTH_PLATFORM_NAMES: [&str; 5] = ["抖音", "快手", "小红书", "微博", "西瓜视频"];

/// 默认预设：多数短视频分享页只对移动端返回完整数据。
pub const DEFAULT_MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

/// 各平台默认来源页。
pub fn default_referer(platform: Platform) -> Option<&'static str> {
    match platform {
        Platform::Douyin => Some("https://www.douyin.com/"),
        Platform::Kuaishou => Some("https://v.kuaishou.com/"),
        Platform::Redbook => Some("https://www.xiaohongshu.com/"),
        Platform::Weibo => Some("https://m.weibo.cn/"),
        Platform::Xigua => Some("https://www.ixigua.com/"),
        _ => None,
    }
}

fn auth_index(platform: Platform) -> Option<usize> {
    AUTH_PLATFORMS.iter().position(|item| *item == platform)
}

/// 该平台是否支持单独设置解析凭据（仅五个短视频平台）。
pub fn supports_platform(platform: Platform) -> bool {
    auth_index(platform).is_some()
}

/// 平台默认请求头预设文本（界面直接展示，也是未配置时实际发送的请求头）。
pub fn default_headers_text(platform: Platform) -> String {
    let mut lines = vec![format!("User-Agent: {DEFAULT_MOBILE_UA}")];
    if let Some(referer) = default_referer(platform) {
        lines.push(format!("Referer: {referer}"));
    }
    lines.join("\n")
}

type CachedAuth = [VideoParseHeaders; 5];

static CURRENT: Lazy<RwLock<CachedAuth>> =
    Lazy::new(|| RwLock::new(std::array::from_fn(|_| VideoParseHeaders::default())));

/// 单个平台当前生效的解析请求头；未配置时为空，仍使用平台默认预设。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoParseHeaders {
    pub cookie: String,
    /// 用户自定义的 User-Agent；为空时使用平台默认预设 UA。
    pub user_agent: String,
    /// 其余请求头（按用户填写顺序保存）。
    pub extra: Vec<(String, String)>,
}

impl VideoParseHeaders {
    pub fn has_header(&self, name: &str) -> bool {
        self.extra
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case(name))
    }

    /// 把用户配置叠加到请求上：
    /// - User-Agent：用户配置 > 调用方显式传入 > 平台默认预设 UA > fallback_ua；
    /// - Referer：用户配置 > 调用方显式传入 > 平台默认来源页；
    /// - Cookie：用户配置优先，未配置时保留调用方（如快手短链）拿到的 Cookie；
    /// - 其他自定义请求头覆盖调用方同名请求头。
    pub fn apply_to_platform(
        &self,
        request: reqwest::RequestBuilder,
        platform: Platform,
        fallback_ua: &str,
        explicit: &[(&str, &str)],
    ) -> reqwest::RequestBuilder {
        use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE, REFERER, USER_AGENT};
        let mut map = HeaderMap::new();

        let explicit_ua = explicit
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("user-agent"))
            .map(|(_, value)| *value);
        let ua = if !self.user_agent.is_empty() {
            self.user_agent.as_str()
        } else if let Some(value) = explicit_ua {
            value
        } else if auth_index(platform).is_some() {
            DEFAULT_MOBILE_UA
        } else {
            fallback_ua
        };
        if let Ok(value) = HeaderValue::from_str(ua) {
            map.insert(USER_AGENT, value);
        }

        for (name, value) in &self.extra {
            if let (Ok(key), Ok(val)) = (
                HeaderName::from_bytes(name.as_bytes()),
                HeaderValue::from_str(value),
            ) {
                map.insert(key, val);
            }
        }
        if !self.cookie.is_empty() {
            if let Ok(value) = HeaderValue::from_str(&self.cookie) {
                map.insert(COOKIE, value);
            }
        }

        let explicit_referer = explicit
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("referer"));
        if !self.has_header("referer") && !explicit_referer {
            if let Some(referer) = default_referer(platform) {
                if let Ok(value) = HeaderValue::from_str(referer) {
                    map.insert(REFERER, value);
                }
            }
        }
        request.headers(map)
    }
}

/// 该平台当前缓存的请求头（未配置时返回空配置，实际请求仍使用默认预设）。
pub fn current_for(platform: Platform) -> VideoParseHeaders {
    let Some(index) = auth_index(platform) else {
        return VideoParseHeaders::default();
    };
    CURRENT
        .read()
        .map(|guard| guard[index].clone())
        .unwrap_or_default()
}

fn set_all(headers: CachedAuth) {
    if let Ok(mut guard) = CURRENT.write() {
        *guard = headers;
    }
}

/// 单个平台的凭据状态摘要；绝不包含 Cookie 或请求头的值。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformStatus {
    /// 平台标识，如 `douyin` / `kuaishou` / `redbook` / `weibo` / `xigua`。
    pub platform: &'static str,
    /// 平台展示名。
    pub name: &'static str,
    /// 是否保存了该平台的 Cookie 或自定义请求头。
    pub configured: bool,
    pub cookie_length: usize,
    /// Cookie 的键名摘要，例如 `sessionid, sid_guard`。
    pub cookie_keys: String,
    /// 已保存的自定义请求头名称列表（只含名称）。
    pub header_names: Vec<String>,
    /// 未配置时使用的默认请求头预设（多行 `Name: Value`）。
    pub default_headers: String,
}

/// 所有平台的凭据状态摘要；绝不回显 Cookie 或请求头的值。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// 是否有任一平台保存了凭据。
    pub configured: bool,
    pub platforms: Vec<PlatformStatus>,
}

pub struct Store {
    file: FileLoginStore,
}

impl Store {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            file: FileLoginStore::new(path),
        }
    }

    fn load(&self) -> Result<Value, String> {
        self.file.load().map_err(|error| error.replace("QQ", "视频"))
    }

    fn write_json(&self, value: &Value) -> Result<(), String> {
        self.file.save(value).map_err(|error| error.replace("QQ", "视频"))
    }

    fn parse_entry(value: &Value) -> Result<VideoParseHeaders, String> {
        let cookie = normalize_cookie(value["cookie"].as_str().unwrap_or(""))?;
        let headers = parse_header_input(&value["headers"])?;
        Ok(VideoParseHeaders {
            cookie,
            user_agent: headers.user_agent,
            extra: strip_cookie_header(headers.extra),
        })
    }

    fn entry_json(headers: &VideoParseHeaders) -> Value {
        let mut list = Vec::new();
        if !headers.user_agent.is_empty() {
            list.push(json!({ "name": "User-Agent", "value": headers.user_agent }));
        }
        for (name, value) in &headers.extra {
            list.push(json!({ "name": name, "value": value }));
        }
        json!({ "cookie": headers.cookie, "headers": list })
    }

    /// 读取全部平台配置；兼容旧版单份全局配置（作为各平台初始值）。
    fn load_all(&self) -> Result<CachedAuth, String> {
        let value = self.load()?;
        let mut all: CachedAuth = std::array::from_fn(|_| VideoParseHeaders::default());
        if let Some(platforms) = value.get("platforms").and_then(Value::as_object) {
            for (index, id) in AUTH_PLATFORM_IDS.iter().enumerate() {
                if let Some(entry) = platforms.get(*id) {
                    all[index] = Self::parse_entry(entry)?;
                }
            }
            return Ok(all);
        }
        // 旧格式：顶层 `cookie` 与 `headers` 同时作用于所有平台。
        if value.get("cookie").is_some() || value.get("headers").is_some() {
            let legacy = Self::parse_entry(&value)?;
            for item in all.iter_mut() {
                *item = legacy.clone();
            }
        }
        Ok(all)
    }

    fn snapshot(all: &CachedAuth) -> Value {
        let mut platforms = Map::new();
        for (index, id) in AUTH_PLATFORM_IDS.iter().enumerate() {
            platforms.insert((*id).to_string(), Self::entry_json(&all[index]));
        }
        json!({
            "version": 2,
            "platforms": platforms,
            "updatedAt": std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_millis() as u64)
                .unwrap_or(0),
        })
    }

    pub fn status(&self) -> Result<Status, String> {
        let all = self.load_all()?;
        let platforms = AUTH_PLATFORMS
            .iter()
            .enumerate()
            .map(|(index, platform)| {
                let headers = &all[index];
                let mut names = Vec::new();
                if !headers.user_agent.is_empty() {
                    names.push("User-Agent".to_string());
                }
                names.extend(headers.extra.iter().map(|(name, _)| name.clone()));
                PlatformStatus {
                    platform: platform.as_str(),
                    name: AUTH_PLATFORM_NAMES[index],
                    configured: !headers.cookie.is_empty() || !names.is_empty(),
                    cookie_length: headers.cookie.len(),
                    cookie_keys: cookie_keys(&headers.cookie),
                    header_names: names,
                    default_headers: default_headers_text(*platform),
                }
            })
            .collect::<Vec<_>>();
        Ok(Status {
            configured: platforms.iter().any(|item| item.configured),
            platforms,
        })
    }

    /// 保存单个平台的凭据并立即刷新缓存；未提供的字段保持原值。
    pub fn save(
        &self,
        platform: &str,
        cookie: Option<&str>,
        headers: Option<&Value>,
    ) -> Result<Status, String> {
        let parsed_platform: Platform = platform
            .parse()
            .map_err(|_| format!("不支持的平台: {platform}"))?;
        let Some(index) = auth_index(parsed_platform) else {
            return Err(format!(
                "平台 {} 不支持视频解析凭据设置（仅抖音 / 快手 / 小红书 / 微博 / 西瓜视频）",
                parsed_platform.as_str()
            ));
        };
        let headers = headers.filter(|value| !value.is_null());
        if cookie.is_none() && headers.is_none() {
            return Err("至少提供 Cookie 或请求头".into());
        }
        let parsed_headers = headers.map(parse_header_input).transpose()?;
        let mut all = self.load_all()?;
        if let Some(cookie) = cookie {
            all[index].cookie = normalize_cookie(cookie)?;
        }
        if let Some(parsed) = parsed_headers {
            all[index].user_agent = parsed.user_agent;
            all[index].extra = strip_cookie_header(parsed.extra);
        }
        self.write_json(&Self::snapshot(&all))?;
        set_all(all);
        self.status()
    }

    /// 清除指定平台的凭据；`platform` 为 `None` 时清除全部平台。
    pub fn clear(&self, platform: Option<&str>) -> Result<(), String> {
        match platform {
            Some(raw) => {
                let parsed_platform: Platform = raw
                    .parse()
                    .map_err(|_| format!("不支持的平台: {raw}"))?;
                let Some(index) = auth_index(parsed_platform) else {
                    return Err(format!(
                        "平台 {} 不支持视频解析凭据设置",
                        parsed_platform.as_str()
                    ));
                };
                let mut all = self.load_all()?;
                all[index] = VideoParseHeaders::default();
                let empty = all
                    .iter()
                    .all(|item| item.cookie.is_empty() && item.user_agent.is_empty() && item.extra.is_empty());
                if empty {
                    self.write_json(&json!({}))?;
                } else {
                    self.write_json(&Self::snapshot(&all))?;
                }
                set_all(all);
                Ok(())
            }
            None => {
                self.write_json(&json!({}))?;
                set_all(std::array::from_fn(|_| VideoParseHeaders::default()));
                Ok(())
            }
        }
    }

    /// 启动时把磁盘上的各平台配置载入缓存；文件异常不影响启动。
    pub fn preload(&self) {
        match self.load_all() {
            Ok(headers) => set_all(headers),
            Err(error) => {
                log::warn!("视频解析请求头读取失败，按未配置处理: {error}");
                set_all(std::array::from_fn(|_| VideoParseHeaders::default()));
            }
        }
    }
}

struct ParsedHeaders {
    user_agent: String,
    extra: Vec<(String, String)>,
}

/// 支持三种输入：
/// - 多行文本 `Name: Value`（每行一条，`#` 开头为注释）；
/// - JSON 对象 `{"User-Agent": "...", "Referer": "..."}`；
/// - JSON 数组 `[{"name": "...", "value": "..."}]`。
fn parse_header_input(raw: &Value) -> Result<ParsedHeaders, String> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    match raw {
        Value::Null => {}
        Value::String(text) => {
            let text = text.trim();
            if text.starts_with('{') || text.starts_with('[') {
                let parsed: Value = serde_json::from_str(text)
                    .map_err(|error| format!("请求头 JSON 格式错误: {error}"))?;
                return parse_header_input(&parsed);
            }
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((name, value)) = line.split_once(':') else {
                    return Err(format!(
                        "请求头格式错误（应为 Name: Value）: {}",
                        line.chars().take(40).collect::<String>()
                    ));
                };
                pairs.push((validate_name(name)?, validate_value(value)?));
            }
        }
        Value::Object(map) => {
            for (name, value) in map {
                let value = value
                    .as_str()
                    .ok_or_else(|| format!("请求头 {name} 的值必须是字符串"))?;
                pairs.push((validate_name(name)?, validate_value(value)?));
            }
        }
        Value::Array(items) => {
            for item in items {
                let name = item["name"].as_str().unwrap_or_default();
                let value = item["value"].as_str().unwrap_or_default();
                pairs.push((validate_name(name)?, validate_value(value)?));
            }
        }
        _ => return Err("请求头必须是文本、JSON 对象或数组".into()),
    }
    if pairs.len() > 24 {
        return Err("自定义请求头最多 24 条".into());
    }

    // User-Agent 单独提取，其余按原顺序保留；Cookie 由专用字段统一管理。
    let mut user_agent = String::new();
    let mut extra = Vec::new();
    for (name, value) in pairs {
        if name.eq_ignore_ascii_case("user-agent") {
            user_agent = value;
        } else {
            // 多行里若也写了 Cookie，保留在 extra；专用 Cookie 字段会覆盖它。
            extra.push((name, value));
        }
    }
    Ok(ParsedHeaders {
        user_agent,
        extra,
    })
}

/// 专用 Cookie 字段优先，避免与多行请求头里的 Cookie 重复发送。
fn strip_cookie_header(extra: Vec<(String, String)>) -> Vec<(String, String)> {
    extra
        .into_iter()
        .filter(|(name, _)| !name.eq_ignore_ascii_case("cookie"))
        .collect()
}

fn validate_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "无效的请求头名称: {}",
            name.chars().take(40).collect::<String>()
        ));
    }
    if matches!(
        name.to_ascii_lowercase().as_str(),
        "host" | "content-length" | "connection" | "transfer-encoding" | "upgrade"
    ) {
        return Err(format!("不允许覆盖请求头 {name}"));
    }
    Ok(name.to_string())
}

fn validate_value(raw: &str) -> Result<String, String> {
    let value = raw.trim();
    if value.len() > 4096 || value.contains(['\r', '\n', '\0']) {
        return Err("请求头值过长或包含非法控制字符".into());
    }
    Ok(value.to_string())
}

fn normalize_cookie(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let cookie = trimmed
        .strip_prefix("Cookie:")
        .or_else(|| trimmed.strip_prefix("cookie:"))
        .unwrap_or(trimmed)
        .trim();
    if cookie.is_empty() {
        return Ok(String::new());
    }
    if cookie.len() > 16384 || cookie.contains(['\r', '\n', '\0']) {
        return Err("Cookie 过长或包含非法控制字符".into());
    }
    Ok(cookie.to_string())
}

fn cookie_keys(cookie: &str) -> String {
    cookie
        .split(';')
        .filter_map(|part| part.split_once('=').map(|(key, _)| key.trim()))
        .filter(|key| !key.is_empty())
        .take(12)
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 这些测试共用进程内缓存，串行执行避免互相覆盖。
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "hd-video-auth-{tag}-{:x}.json",
            rand::random::<u64>()
        ))
    }

    #[test]
    fn parses_multiline_headers_and_extracts_user_agent() {
        let parsed = parse_header_input(&json!(
            "User-Agent: Mozilla/5.0 Test\nReferer: https://www.douyin.com/\n# 注释\nX-Token: abc"
        ))
        .unwrap();
        assert_eq!(parsed.user_agent, "Mozilla/5.0 Test");
        assert_eq!(parsed.extra.len(), 2);
        assert_eq!(parsed.extra[0].0, "Referer");
    }

    #[test]
    fn parses_object_and_array_forms() {
        let parsed = parse_header_input(&json!({"Referer": "https://weibo.com"})).unwrap();
        assert_eq!(
            parsed.extra,
            vec![("Referer".into(), "https://weibo.com".into())]
        );
        let parsed = parse_header_input(&json!([{"name": "X-A", "value": "1"}])).unwrap();
        assert_eq!(parsed.extra, vec![("X-A".into(), "1".into())]);
    }

    #[test]
    fn rejects_invalid_header_names_and_control_chars() {
        assert!(parse_header_input(&json!("Host: evil.com")).is_err());
        assert!(parse_header_input(&json!("Bad Name: x")).is_err());
        assert!(parse_header_input(&json!("X-A: a\rX-B: b")).is_err());
        assert!(parse_header_input(&json!("not a header")).is_err());
    }

    #[test]
    fn status_is_per_platform_and_never_exposes_values() {
        let _guard = lock();
        let path = temp_path("per-platform");
        let store = Store::new(&path);
        let status = store
            .save(
                "douyin",
                Some("sessionid=secret-dy"),
                Some(&json!("Referer: https://www.douyin.com/\nX-Token: hidden")),
            )
            .unwrap();
        assert_eq!(status.platforms.len(), 5);
        let douyin = status
            .platforms
            .iter()
            .find(|item| item.platform == "douyin")
            .unwrap();
        assert!(douyin.configured);
        assert_eq!(douyin.cookie_keys, "sessionid");
        assert_eq!(douyin.header_names, ["Referer", "X-Token"]);
        assert_eq!(douyin.name, "抖音");
        assert!(douyin.default_headers.contains("User-Agent: "));
        assert!(douyin
            .default_headers
            .contains("Referer: https://www.douyin.com/"));

        let weibo = status
            .platforms
            .iter()
            .find(|item| item.platform == "weibo")
            .unwrap();
        assert!(!weibo.configured);
        assert_eq!(weibo.cookie_length, 0);
        assert!(weibo.default_headers.contains("Referer: https://m.weibo.cn/"));

        let text = serde_json::to_string(&status).unwrap();
        assert!(!text.contains("secret-dy"));
        assert!(!text.contains("hidden"));

        // 第二个平台独立保存，不影响第一个平台。
        store
            .save("weibo", Some("SUB=weibo-cookie"), None)
            .unwrap();
        assert_eq!(current_for(Platform::Douyin).cookie, "sessionid=secret-dy");
        assert_eq!(current_for(Platform::Weibo).cookie, "SUB=weibo-cookie");
        assert!(current_for(Platform::Kuaishou).cookie.is_empty());

        // 只更新请求头时，原有 Cookie 保持不变。
        store
            .save("douyin", None, Some(&json!("X-New: 1")))
            .unwrap();
        let douyin = current_for(Platform::Douyin);
        assert_eq!(douyin.cookie, "sessionid=secret-dy");
        assert_eq!(douyin.extra, vec![("X-New".into(), "1".into())]);

        // 清除一个平台不影响其他平台。
        store.clear(Some("douyin")).unwrap();
        assert!(current_for(Platform::Douyin).cookie.is_empty());
        assert!(current_for(Platform::Douyin).extra.is_empty());
        assert_eq!(current_for(Platform::Weibo).cookie, "SUB=weibo-cookie");

        store.clear(None).unwrap();
        assert!(!store.status().unwrap().configured);
        assert!(current_for(Platform::Weibo).cookie.is_empty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn legacy_global_credentials_are_migrated_per_platform() {
        let _guard = lock();
        let path = temp_path("legacy");
        let store = Store::new(&path);
        store
            .write_json(&json!({
                "cookie": "sessionid=legacy",
                "headers": "Referer: https://legacy.example/\nX-Old: yes",
                "updatedAt": 1
            }))
            .unwrap();
        store.preload();
        let status = store.status().unwrap();
        assert!(status.configured);
        assert!(status.platforms.iter().all(|item| item.configured));
        assert_eq!(current_for(Platform::Douyin).cookie, "sessionid=legacy");
        assert_eq!(current_for(Platform::Xigua).cookie, "sessionid=legacy");

        store
            .save("kuaishou", Some("kuaishou=only"), None)
            .unwrap();
        assert_eq!(current_for(Platform::Kuaishou).cookie, "kuaishou=only");
        // 只保存 Cookie 时保留迁移过来的请求头。
        assert_eq!(current_for(Platform::Kuaishou).extra.len(), 2);
        store
            .save("kuaishou", None, Some(&json!("X-New: 1")))
            .unwrap();
        assert_eq!(current_for(Platform::Kuaishou).cookie, "kuaishou=only");
        assert_eq!(
            current_for(Platform::Kuaishou).extra,
            vec![("X-New".into(), "1".into())]
        );
        // 其他平台仍保留旧配置，首次保存后文件不再使用旧格式。
        assert_eq!(current_for(Platform::Douyin).cookie, "sessionid=legacy");
        let raw: Value = store.load().unwrap();
        assert!(raw.get("platforms").is_some());
        assert!(raw.get("cookie").is_none());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn rejects_unsupported_platforms_and_empty_updates() {
        let _guard = lock();
        let path = temp_path("invalid");
        let store = Store::new(&path);
        assert!(store.save("qqmusic", Some("a=b"), None).is_err());
        assert!(store.save("bilibili", Some("a=b"), None).is_err());
        assert!(store.save("unknown", Some("a=b"), None).is_err());
        assert!(store.save("douyin", None, None).is_err());
        assert!(store.save("douyin", None, Some(&Value::Null)).is_err());
        assert!(store.clear(Some("qqmusic")).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn applies_default_preset_and_respects_overrides() {
        let _guard = lock();
        let platform = Platform::Douyin;
        let empty = VideoParseHeaders::default();
        let request = empty
            .apply_to_platform(
                reqwest::Client::new().get("https://example.com/"),
                platform,
                "fallback-ua",
                &[],
            )
            .build()
            .unwrap();
        assert_eq!(
            request.headers().get(reqwest::header::USER_AGENT).unwrap(),
            DEFAULT_MOBILE_UA
        );
        assert_eq!(
            request.headers().get(reqwest::header::REFERER).unwrap(),
            "https://www.douyin.com/"
        );

        let custom = VideoParseHeaders {
            cookie: "sessionid=abc".into(),
            user_agent: "Custom-UA".into(),
            extra: vec![("Referer".into(), "https://custom.example/".into())],
        };
        let request = custom
            .apply_to_platform(
                reqwest::Client::new().get("https://example.com/"),
                platform,
                "fallback-ua",
                &[("Referer", "https://explicit.example/")],
            )
            .build()
            .unwrap();
        assert_eq!(
            request.headers().get(reqwest::header::USER_AGENT).unwrap(),
            "Custom-UA"
        );
        assert_eq!(
            request.headers().get(reqwest::header::REFERER).unwrap(),
            "https://custom.example/"
        );
        assert_eq!(
            request.headers().get(reqwest::header::COOKIE).unwrap(),
            "sessionid=abc"
        );

        // 调用方显式传入的 Referer（如微博视频页）优先于平台默认来源页。
        let request = empty
            .apply_to_platform(
                reqwest::Client::new()
                    .get("https://example.com/")
                    .header("Referer", "https://h5.video.weibo.com/show/123"),
                Platform::Weibo,
                "fallback-ua",
                &[("Referer", "https://h5.video.weibo.com/show/123")],
            )
            .build()
            .unwrap();
        assert_eq!(
            request.headers().get(reqwest::header::REFERER).unwrap(),
            "https://h5.video.weibo.com/show/123"
        );
    }
}
