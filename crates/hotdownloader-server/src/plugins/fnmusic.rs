//! 飞牛音乐（fnOS / trim.music）曲库扫描插件。
//!
//! 协议参考社区客户端：`POST {base}/user/password-login`（密码 SHA-256）换取
//! `data.userToken`，之后带 `Cookie: music-token=<token>` 调用扫描接口。

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// 任务完成后的触发方式：立即扫描或延迟若干秒扫描。
/// 兼容旧配置保留 `Schedule`，加载时会迁移为独立的定时扫描开关。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ScanMode {
    Immediate,
    #[default]
    Delay,
    Schedule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FnMusicConfig {
    pub enabled: bool,
    /// 形如 `http://192.168.1.10:5666`，也接受完整 `/music/api/v1` 前缀。
    pub base_url: String,
    pub username: String,
    pub password: String,
    pub scan_mode: ScanMode,
    pub delay_seconds: u64,
    /// 独立定时扫描开关：按固定间隔自动扫描，与任务完成触发的扫描互不影响。
    pub schedule_enabled: bool,
    /// 定时扫描间隔（分钟）。
    pub interval_minutes: u64,
    /// 定时扫描选中的音乐库 `guid` 列表；为空表示扫描全部音乐库。
    pub schedule_library_guids: Vec<String>,
    /// `true` 走 `/shared-library/scan-all`，否则走增量 `/shared-library/scan`。
    pub scan_all: bool,
    /// 增量扫描只扫指定音乐库（`guid`）；为空表示扫描账号下全部音乐库。
    pub library_guid: String,
    pub scan_on_delete: bool,
}

impl Default for FnMusicConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            username: String::new(),
            password: String::new(),
            scan_mode: ScanMode::Delay,
            delay_seconds: 30,
            schedule_enabled: false,
            interval_minutes: 720,
            schedule_library_guids: Vec::new(),
            scan_all: false,
            library_guid: String::new(),
            scan_on_delete: true,
        }
    }
}

impl FnMusicConfig {
    /// 关掉插件时仍要校验已填写的地址，避免保存出无法修复的配置。
    fn validate(&self) -> Result<(), String> {
        if self.base_url.trim().is_empty() {
            if self.enabled {
                return Err("请填写飞牛 NAS 地址".into());
            }
            return Ok(());
        }
        api_base(&self.base_url)?;
        if self.enabled && (self.username.trim().is_empty() || self.password.is_empty()) {
            return Err("启用插件前请填写飞牛音乐账号和密码".into());
        }
        if !(1..=1440).contains(&self.interval_minutes) {
            return Err("定时间隔需在 1–1440 分钟之间".into());
        }
        if self.delay_seconds > 3600 {
            return Err("延迟秒数不能超过 3600".into());
        }
        Ok(())
    }
}

/// 把用户填写的地址规范成 API 根，兼容带不带 `/music/api/v1` 两种写法。
pub fn api_base(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("请填写飞牛 NAS 地址".into());
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let url = reqwest::Url::parse(&with_scheme).map_err(|_| "飞牛地址格式无效".to_string())?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("飞牛地址必须以 http:// 或 https:// 开头".into());
    }
    if with_scheme.ends_with("/music/api/v1") {
        Ok(with_scheme)
    } else {
        Ok(format!("{with_scheme}/music/api/v1"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    /// 触发时间（Unix 毫秒），前端自行格式化。
    pub at: u64,
    pub success: bool,
    pub message: String,
    pub trigger: String,
}

/// 飞牛音乐中的一个音乐库文件夹（用于下拉选择）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FnMusicLibrary {
    pub guid: String,
    pub name: String,
    pub path: String,
}

impl FnMusicLibrary {
    /// 展示与提示用短名称：优先音乐库名称，缺失时退到路径最后一级，避免展示长路径。
    pub fn display_label(&self) -> &str {
        if !self.name.trim().is_empty() {
            return self.name.trim();
        }
        let segment = self
            .path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or("")
            .trim();
        if !segment.is_empty() {
            return segment;
        }
        self.guid.as_str()
    }
}

/// 飞牛音乐里的一首可播放曲目（点歌匹配与取流都只用这几个字段）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FnTrack {
    pub guid: String,
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration_ms: u64,
    /// 音频格式（mp3 / flac / m4a…），用于展示名与 MIME 兜底。
    #[serde(default)]
    pub format: String,
}

impl FnTrack {
    pub fn artist_text(&self) -> String {
        self.artists.join(" / ")
    }

    /// 展示与日志用名称，例如 `海阔天空 - Beyond.flac`。
    pub fn display_name(&self) -> String {
        let artist = self.artist_text();
        let base = if artist.is_empty() {
            self.title.clone()
        } else {
            format!("{} - {}", self.title, artist)
        };
        if self.format.is_empty() {
            base
        } else {
            format!("{base}.{}", self.format)
        }
    }
}

/// 飞牛音乐里的一个歌单（列表页与语音点歌用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FnPlaylist {
    pub guid: String,
    pub name: String,
    #[serde(default)]
    pub track_count: u64,
}

/// 配置与最近一次扫描结果，持久化到 `data/plugins.json`。
pub struct FnMusicStore {
    path: PathBuf,
    config: RwLock<FnMusicConfig>,
    last: RwLock<Option<ScanReport>>,
}

impl FnMusicStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("plugins.json");
        let stored = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .map(|root| root["fnmusic"].clone());
        let legacy_without_schedule = stored
            .as_ref()
            .is_some_and(|value| value.get("scheduleEnabled").is_none());
        let mut config = stored
            .and_then(|value| serde_json::from_value::<FnMusicConfig>(value).ok())
            .unwrap_or_default();
        // 旧版「只按固定间隔扫描」迁移为独立的定时扫描开关。
        if config.scan_mode == ScanMode::Schedule {
            config.scan_mode = ScanMode::Delay;
            config.schedule_enabled = true;
        } else if legacy_without_schedule && config.interval_minutes == 30 {
            // 早期保存的配置里没有独立定时扫描字段，间隔沿用旧默认 30 分钟，这里升到新默认 720。
            config.interval_minutes = 720;
        }
        Self {
            path,
            config: RwLock::new(config),
            last: RwLock::new(None),
        }
    }

    pub fn config(&self) -> FnMusicConfig {
        self.config.read().unwrap().clone()
    }

    pub fn last(&self) -> Option<ScanReport> {
        self.last.read().unwrap().clone()
    }

    pub fn record(&self, report: ScanReport) {
        *self.last.write().unwrap() = Some(report);
    }

    /// 保存前端提交的配置；`password` 为空表示沿用旧密码。
    pub fn apply(&self, payload: &Value) -> Result<FnMusicConfig, String> {
        let next = self.merge(payload)?;
        self.persist(&next)?;
        *self.config.write().unwrap() = next.clone();
        Ok(next)
    }

    /// 合并但不落盘，供「测试连接」用未保存的表单值验证。
    pub fn preview(&self, payload: &Value) -> Result<FnMusicConfig, String> {
        self.merge(payload)
    }

    fn merge(&self, payload: &Value) -> Result<FnMusicConfig, String> {
        let mut next = self.config();
        if let Some(value) = payload.get("enabled").and_then(Value::as_bool) {
            next.enabled = value;
        }
        if let Some(value) = payload.get("baseUrl").and_then(Value::as_str) {
            next.base_url = value.trim().to_string();
        }
        if let Some(value) = payload.get("username").and_then(Value::as_str) {
            next.username = value.trim().to_string();
        }
        if let Some(value) = payload.get("password").and_then(Value::as_str) {
            if !value.is_empty() {
                next.password = value.to_string();
            }
        }
        if let Some(value) = payload.get("scanMode") {
            next.scan_mode = serde_json::from_value(value.clone())
                .map_err(|_| "扫描方式无效".to_string())?;
        }
        if let Some(value) = payload.get("delaySeconds").and_then(Value::as_u64) {
            next.delay_seconds = value;
        }
        if let Some(value) = payload.get("scheduleEnabled").and_then(Value::as_bool) {
            next.schedule_enabled = value;
        }
        if let Some(value) = payload.get("intervalMinutes").and_then(Value::as_u64) {
            next.interval_minutes = value;
        }
        if let Some(values) = payload.get("scheduleLibraryGuids").and_then(Value::as_array) {
            let mut selected: Vec<String> = Vec::new();
            for guid in values.iter().filter_map(Value::as_str) {
                let guid = guid.trim();
                if !guid.is_empty() && !selected.iter().any(|item| item == guid) {
                    selected.push(guid.to_string());
                }
            }
            next.schedule_library_guids = selected;
        }
        if let Some(value) = payload.get("scanAll").and_then(Value::as_bool) {
            next.scan_all = value;
        }
        if let Some(value) = payload.get("libraryGuid").and_then(Value::as_str) {
            next.library_guid = value.trim().to_string();
        }
        if let Some(value) = payload.get("scanOnDelete").and_then(Value::as_bool) {
            next.scan_on_delete = value;
        }
        next.validate()?;
        Ok(next)
    }

    fn persist(&self, config: &FnMusicConfig) -> Result<(), String> {
        let mut root = std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        root["fnmusic"] = serde_json::to_value(config).map_err(|error| error.to_string())?;
        let bytes = serde_json::to_vec_pretty(&root).map_err(|error| error.to_string())?;
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes).map_err(|error| format!("写入插件配置失败: {error}"))?;
        std::fs::rename(&temporary, &self.path)
            .map_err(|error| format!("保存插件配置失败: {error}"))
    }

    /// 返回给前端时隐藏密码，只暴露是否已设置。
    pub fn public_view(&self) -> Value {
        let config = self.config();
        json!({
            "enabled": config.enabled,
            "baseUrl": config.base_url,
            "username": config.username,
            "hasPassword": !config.password.is_empty(),
            "scanMode": config.scan_mode,
            "delaySeconds": config.delay_seconds,
            "scheduleEnabled": config.schedule_enabled,
            "intervalMinutes": config.interval_minutes,
            "scheduleLibraryGuids": config.schedule_library_guids,
            "scanAll": config.scan_all,
            "libraryGuid": config.library_guid,
            "scanOnDelete": config.scan_on_delete,
        })
    }
}

/// 飞牛音乐 HTTP 客户端。局域网部署常用自签证书，这里放行证书校验。
pub struct FnMusicClient {
    http: reqwest::Client,
}

impl FnMusicClient {
    pub fn new() -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|error| format!("初始化 HTTP 客户端失败: {error}"))?;
        Ok(Self { http })
    }

    /// 账号密码登录，返回 `music-token`。
    pub async fn login(
        &self,
        base: &str,
        username: &str,
        password: &str,
    ) -> Result<String, String> {
        let digest = Sha256::digest(password.as_bytes());
        let password_hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        let body = json!({
            "username": username,
            "password": password_hash,
            "deviceId": device_id(),
        });
        let response = self
            .http
            .post(format!("{base}/user/password-login"))
            .json(&body)
            .send()
            .await
            .map_err(|error| format!("连接飞牛失败: {error}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| format!("登录响应不是 JSON（HTTP {status}）: {}", preview(&text)))?;
        if value["code"].as_i64() != Some(0) {
            return Err(format!(
                "登录失败（HTTP {status}，code={}）：{}",
                value["code"],
                value["msg"].as_str().unwrap_or("")
            ));
        }
        value["data"]["userToken"]
            .as_str()
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .ok_or_else(|| "登录成功但响应缺少 userToken".to_string())
    }

    /// 触发全量扫描：该接口没有业务请求体，不能发送 `{}`。
    pub async fn scan_all(&self, base: &str, token: &str) -> Result<String, String> {
        self.post_scan(base, token, "/shared-library/scan-all", None).await?;
        Ok("已触发全量扫描".to_string())
    }

    /// 读取当前账号可访问的音乐库文件夹列表。
    pub async fn list_libraries(
        &self,
        base: &str,
        token: &str,
    ) -> Result<Vec<FnMusicLibrary>, String> {
        let response = self
            .http
            .get(format!("{base}/shared-library/list"))
            .header("Cookie", format!("music-token={token}"))
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|error| format!("请求音乐库列表失败: {error}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let value = parse_response(&text, status, "读取音乐库列表失败")?;
        check_code(&value, status, "读取音乐库列表失败")?;
        parse_libraries(&value)
    }

    /// 逐个音乐库扫描：`/shared-library/scan` 需要指定音乐库 `guid`。
    /// `library_guids` 为空时扫描全部音乐库，否则只扫描指定的那些。
    /// `action` 只用于返回文案（如「增量扫描」「全量扫描」「定时扫描」）。
    pub async fn scan_libraries(
        &self,
        base: &str,
        token: &str,
        library_guids: &[String],
        action: &str,
    ) -> Result<String, String> {
        let libraries = self.list_libraries(base, token).await?;
        if libraries.is_empty() {
            return Err("没有可扫描的音乐文件夹，请先在飞牛音乐中添加音乐库".to_string());
        }
        let requested: Vec<&str> = library_guids
            .iter()
            .map(|guid| guid.trim())
            .filter(|guid| !guid.is_empty())
            .collect();
        let targets: Vec<&FnMusicLibrary> = if requested.is_empty() {
            libraries.iter().collect()
        } else {
            let mut found = Vec::new();
            for guid in &requested {
                match libraries.iter().find(|library| library.guid == *guid) {
                    Some(library) => found.push(library),
                    None => {
                        return Err(
                            "未找到所选音乐库，可能已在飞牛音乐中删除，请在插件设置中重新选择"
                                .to_string(),
                        );
                    }
                }
            }
            found
        };
        for library in &targets {
            let body = serde_json::to_string(&json!({ "guid": library.guid }))
                .map_err(|error| error.to_string())?;
            self.post_scan(base, token, "/shared-library/scan", Some(&body))
                .await?;
        }
        if targets.len() == 1 {
            let label = targets[0].display_label();
            return Ok(format!("已触发{action}（{label}）"));
        }
        Ok(format!("已触发{action}（{} 个音乐库）", targets.len()))
    }

    async fn post_scan(
        &self,
        base: &str,
        token: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<Value, String> {
        let mut request = self
            .http
            .post(format!("{base}{path}"))
            .header("Cookie", format!("music-token={token}"))
            .header("Accept", "application/json");
        if let Some(body) = body {
            request = request
                .header("Content-Type", "application/json")
                .body(body.to_string());
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("请求扫描接口失败: {error}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let value = parse_response(&text, status, "扫描失败")?;
        check_code(&value, status, "扫描失败")?;
        Ok(value)
    }

    /// 读取账号下全部曲目，点歌时在本地按歌名 / 歌手匹配（保留听错一字的容错）。
    pub async fn list_tracks(&self, base: &str, token: &str) -> Result<Vec<FnTrack>, String> {
        /// 分页大小；服务端可能返回更小的页，所以按 total 继续翻页。
        const PAGE_SIZE: u64 = 200;
        let mut tracks: Vec<FnTrack> = Vec::new();
        let mut page = 1u64;
        loop {
            let url = format!("{base}/track/list?page={page}&size={PAGE_SIZE}");
            let response = self
                .http
                .get(&url)
                .header("Cookie", format!("music-token={token}"))
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|error| format!("请求曲库列表失败: {error}"))?;
            let status = response.status();
            let text = response.text().await.unwrap_or_default();
            let value = parse_response(&text, status, "读取飞牛曲库失败")?;
            check_code(&value, status, "读取飞牛曲库失败")?;
            let (batch, total) = parse_tracks(&value)?;
            let batch_len = batch.len();
            tracks.extend(batch);
            if batch_len == 0 || tracks.len() as u64 >= total || page >= 1000 {
                break;
            }
            page += 1;
        }
        Ok(tracks)
    }

    async fn get_json(&self, url: &str, token: &str, action: &str) -> Result<Value, String> {
        let response = self
            .http
            .get(url)
            .header("Cookie", format!("music-token={token}"))
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|error| format!("{action}: 请求失败 {error}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let value = parse_response(&text, status, action)?;
        check_code(&value, status, action)?;
        Ok(value)
    }

    /// 读取账号下的全部歌单；列表接口不带曲目数时再用批量详情补齐。
    pub async fn list_playlists(
        &self,
        base: &str,
        token: &str,
    ) -> Result<Vec<FnPlaylist>, String> {
        const PAGE_SIZE: u64 = 200;
        let mut playlists: Vec<FnPlaylist> = Vec::new();
        let mut page = 1u64;
        loop {
            let url = format!("{base}/playlist/list?page={page}&size={PAGE_SIZE}");
            let value = self.get_json(&url, token, "读取飞牛歌单失败").await?;
            let data = &value["data"];
            let list = data["list"].as_array().cloned().unwrap_or_default();
            let total = data["total"].as_u64().unwrap_or(list.len() as u64);
            let batch_len = list.len();
            for item in &list {
                let Some(guid) = item["guid"].as_str().filter(|guid| !guid.is_empty()) else {
                    continue;
                };
                playlists.push(FnPlaylist {
                    guid: guid.to_string(),
                    name: item["name"].as_str().unwrap_or("").to_string(),
                    track_count: item["trackCount"].as_u64().unwrap_or(0),
                });
            }
            if batch_len == 0 || playlists.len() as u64 >= total || page >= 100 {
                break;
            }
            page += 1;
        }
        if !playlists.is_empty() && playlists.iter().all(|item| item.track_count == 0) {
            let guids = playlists
                .iter()
                .map(|item| item.guid.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let url = format!("{base}/playlist/batch-detail?guids={guids}");
            if let Ok(value) = self.get_json(&url, token, "读取飞牛歌单详情失败").await {
                if let Some(list) = value["data"]["list"].as_array() {
                    for item in list {
                        let Some(guid) = item["guid"].as_str() else { continue };
                        let Some(count) = item["trackCount"].as_u64() else { continue };
                        if let Some(playlist) = playlists.iter_mut().find(|p| p.guid == guid) {
                            playlist.track_count = count;
                        }
                    }
                }
            }
        }
        Ok(playlists)
    }

    /// 读取一个歌单里的全部曲目，保持歌单里的顺序。
    pub async fn playlist_tracks(
        &self,
        base: &str,
        token: &str,
        playlist_guid: &str,
    ) -> Result<Vec<FnTrack>, String> {
        const PAGE_SIZE: u64 = 200;
        let mut tracks: Vec<FnTrack> = Vec::new();
        let mut page = 1u64;
        loop {
            let url = format!(
                "{base}/track/playlist-detail/list?playlistGUID={playlist_guid}&page={page}&size={PAGE_SIZE}"
            );
            let value = self.get_json(&url, token, "读取歌单曲目失败").await?;
            let (batch, total) = parse_tracks(&value)?;
            let batch_len = batch.len();
            tracks.extend(batch);
            if batch_len == 0 || tracks.len() as u64 >= total || page >= 100 {
                break;
            }
            page += 1;
        }
        Ok(tracks)
    }

    /// 打开一首歌的音频流；透传 `Range`，响应体由调用方流式转发给音箱。
    pub async fn stream_track(
        &self,
        base: &str,
        token: &str,
        guid: &str,
        range: Option<&str>,
    ) -> Result<reqwest::Response, String> {
        let url = format!("{base}/track/stream?guid={guid}");
        let mut request = self
            .http
            .get(url)
            .header("Cookie", format!("music-token={token}"))
            .header("Accept", "*/*");
        if let Some(value) = range.map(str::trim).filter(|value| !value.is_empty()) {
            request = request.header("Range", value);
        }
        let response = request
            .send()
            .await
            .map_err(|error| format!("连接飞牛取流失败: {error}"))?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        if matches!(status.as_u16(), 401 | 403) {
            return Err("token 已过期".to_string());
        }
        let text = response.text().await.unwrap_or_default();
        if let Ok(value) = serde_json::from_str::<Value>(&text) {
            if let Err(error) = check_code(&value, status, "读取音频失败") {
                return Err(error);
            }
        }
        Err(format!(
            "读取音频失败（HTTP {status}）：{}",
            preview(&text)
        ))
    }
}

fn parse_libraries(value: &Value) -> Result<Vec<FnMusicLibrary>, String> {
    let list = value["data"]["list"]
        .as_array()
        .ok_or_else(|| "音乐库列表响应缺少 data.list".to_string())?;
    Ok(list
        .iter()
        .filter_map(|item| {
            let guid = item["guid"].as_str().filter(|guid| !guid.is_empty())?;
            Some(FnMusicLibrary {
                guid: guid.to_string(),
                name: item["name"].as_str().unwrap_or("").to_string(),
                path: item["path"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect())
}

fn parse_tracks(value: &Value) -> Result<(Vec<FnTrack>, u64), String> {
    let data = &value["data"];
    let list = data["list"]
        .as_array()
        .ok_or_else(|| "曲目列表响应缺少 data.list".to_string())?;
    let total = data["total"].as_u64().unwrap_or(list.len() as u64);
    let tracks = list
        .iter()
        .filter_map(|item| {
            let guid = item["guid"].as_str().filter(|guid| !guid.is_empty())?;
            let title = item["title"].as_str().unwrap_or("").to_string();
            let artists = item["artists"]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|artist| artist["name"].as_str())
                        .filter(|name| !name.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let album = item["album"]["name"].as_str().unwrap_or("").to_string();
            let duration_ms = item["duration"].as_u64().unwrap_or(0);
            let format = item["audioSpec"]["format"]
                .as_str()
                .filter(|format| !format.is_empty())
                .or_else(|| item["audioSpec"]["codec"].as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            Some(FnTrack {
                guid: guid.to_string(),
                title,
                artists,
                album,
                duration_ms,
                format,
            })
        })
        .collect();
    Ok((tracks, total))
}

fn parse_response(text: &str, status: reqwest::StatusCode, action: &str) -> Result<Value, String> {
    serde_json::from_str(text)
        .map_err(|_| format!("{action}响应不是 JSON（HTTP {status}）: {}", preview(text)))
}

/// 统一校验业务码；未授权类错误统一转成 `token 已过期` 触发重登。
fn check_code(value: &Value, status: reqwest::StatusCode, action: &str) -> Result<(), String> {
    let code = value["code"].as_i64().unwrap_or(-1);
    if code == 0 {
        return Ok(());
    }
    if matches!(code, 120001 | 99999) || status == reqwest::StatusCode::UNAUTHORIZED {
        return Err("token 已过期".to_string());
    }
    let message = value["msg"].as_str().unwrap_or("");
    let detail = if message.is_empty() || message.eq_ignore_ascii_case("unknown error") {
        "服务端未返回具体原因，请确认该账号为管理员且飞牛音乐已启用音乐库"
    } else {
        message
    };
    Err(format!("{action}（HTTP {status}，code={code}）：{detail}"))
}

/// 登录后执行扫描；token 过期时重新登录再试一次。
pub async fn run_scan(config: &FnMusicConfig) -> Result<String, String> {
    let base = api_base(&config.base_url)?;
    let client = FnMusicClient::new()?;
    let token = client
        .login(&base, &config.username, &config.password)
        .await?;
    match scan_with_token(&client, &base, &token, config).await {
        Ok(message) => Ok(message),
        Err(error) if error.contains("token 已过期") => {
            let token = client
                .login(&base, &config.username, &config.password)
                .await?;
            scan_with_token(&client, &base, &token, config).await
        }
        Err(error) => Err(error),
    }
}

async fn scan_with_token(
    client: &FnMusicClient,
    base: &str,
    token: &str,
    config: &FnMusicConfig,
) -> Result<String, String> {
    if config.scan_all && config.library_guid.trim().is_empty() {
        return client.scan_all(base, token).await;
    }
    let action = if config.scan_all { "全量扫描" } else { "增量扫描" };
    let selected: Vec<String> = {
        let guid = config.library_guid.trim();
        if guid.is_empty() {
            Vec::new()
        } else {
            vec![guid.to_string()]
        }
    };
    client.scan_libraries(base, token, &selected, action).await
}

/// 定时扫描：只扫描定时扫描多选里勾选的音乐库；未勾选则扫描全部音乐库。
pub async fn run_scheduled_scan(config: &FnMusicConfig) -> Result<String, String> {
    let base = api_base(&config.base_url)?;
    let client = FnMusicClient::new()?;
    let token = client
        .login(&base, &config.username, &config.password)
        .await?;
    match scan_scheduled_with_token(&client, &base, &token, config).await {
        Ok(message) => Ok(message),
        Err(error) if error.contains("token 已过期") => {
            let token = client
                .login(&base, &config.username, &config.password)
                .await?;
            scan_scheduled_with_token(&client, &base, &token, config).await
        }
        Err(error) => Err(error),
    }
}

async fn scan_scheduled_with_token(
    client: &FnMusicClient,
    base: &str,
    token: &str,
    config: &FnMusicConfig,
) -> Result<String, String> {
    client
        .scan_libraries(base, token, &config.schedule_library_guids, "定时扫描")
        .await
}

/// 登录并读取可选音乐库列表，供设置页下拉框使用。
pub async fn list_library_options(config: &FnMusicConfig) -> Result<Vec<FnMusicLibrary>, String> {
    let base = api_base(&config.base_url)?;
    let client = FnMusicClient::new()?;
    let token = client
        .login(&base, &config.username, &config.password)
        .await?;
    client.list_libraries(&base, &token).await
}

/// 只验证地址与凭据，不触发扫描。
pub async fn test_login(config: &FnMusicConfig) -> Result<String, String> {
    let base = api_base(&config.base_url)?;
    let client = FnMusicClient::new()?;
    client
        .login(&base, &config.username, &config.password)
        .await
        .map(|_| format!("连接成功，已登录 {}", config.username))
}

fn device_id() -> String {
    // 只需在设备间可区分；用时间戳混合进程号，避免为此引入随机数依赖。
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    format!("{:032x}", nanos ^ ((std::process::id() as u128) << 64))
}

fn preview(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= 160 {
        return trimmed.to_string();
    }
    trimmed.chars().take(160).collect::<String>() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_base_accepts_host_port_and_full_prefix() {
        assert_eq!(
            api_base("192.168.1.10:5666").unwrap(),
            "http://192.168.1.10:5666/music/api/v1"
        );
        assert_eq!(
            api_base("https://nas.example.com/music/api/v1/").unwrap(),
            "https://nas.example.com/music/api/v1"
        );
        assert!(api_base("ftp://nas").is_err());
    }

    #[test]
    fn parse_libraries_keeps_guid_name_and_path() {
        let value = json!({
            "code": 0,
            "data": { "list": [
                { "guid": "g1", "name": "我的音乐", "path": "/music" },
                { "guid": "", "name": "无效项", "path": "/x" }
            ] }
        });
        let libraries = parse_libraries(&value).unwrap();
        assert_eq!(
            libraries,
            vec![FnMusicLibrary {
                guid: "g1".into(),
                name: "我的音乐".into(),
                path: "/music".into(),
            }]
        );
    }

    #[test]
    fn parse_tracks_reads_artist_album_and_format() {
        let value = json!({
            "code": 0,
            "data": {
                "total": 1,
                "list": [{
                    "guid": "track-1",
                    "title": "海阔天空",
                    "duration": 326005,
                    "artists": [{ "name": "Beyond" }],
                    "album": { "name": "乐与怒" },
                    "audioSpec": { "format": "flac" }
                }]
            }
        });
        let (tracks, total) = parse_tracks(&value).unwrap();
        assert_eq!(total, 1);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].guid, "track-1");
        assert_eq!(tracks[0].title, "海阔天空");
        assert_eq!(tracks[0].artists, vec!["Beyond".to_string()]);
        assert_eq!(tracks[0].album, "乐与怒");
        assert_eq!(tracks[0].format, "flac");
        assert_eq!(tracks[0].display_name(), "海阔天空 - Beyond.flac");
    }

    #[test]
    fn legacy_schedule_mode_migrates_to_standalone_switch() {
        let dir = std::env::temp_dir().join(format!(
            "hotdownloader-fnmusic-test-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("plugins.json");
        std::fs::write(
            &file,
            r#"{"fnmusic":{"enabled":true,"baseUrl":"http://nas:5666","username":"admin","password":"secret","scanMode":"schedule","intervalMinutes":45}}"#,
        )
        .unwrap();
        let store = FnMusicStore::load(&dir);
        let config = store.config();
        assert_eq!(config.scan_mode, ScanMode::Delay);
        assert!(config.schedule_enabled);
        assert_eq!(config.interval_minutes, 45);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enabled_config_requires_credentials_and_bounds() {
        let mut config = FnMusicConfig {
            enabled: true,
            base_url: "http://nas:5666".into(),
            ..Default::default()
        };
        assert!(config.validate().is_err());
        config.username = "admin".into();
        config.password = "secret".into();
        assert!(config.validate().is_ok());
        config.delay_seconds = 7200;
        assert!(config.validate().is_err());
        config.delay_seconds = 30;
        config.interval_minutes = 0;
        assert!(config.validate().is_err());
    }
}
