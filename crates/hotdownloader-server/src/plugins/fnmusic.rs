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

/// 触发方式：任务完成立即扫、延迟若干秒扫，或只按固定间隔扫。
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
    pub interval_minutes: u64,
    /// `true` 走 `/shared-library/scan-all`，否则走增量 `/shared-library/scan`。
    pub scan_all: bool,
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
            interval_minutes: 30,
            scan_all: false,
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

/// 配置与最近一次扫描结果，持久化到 `data/plugins.json`。
pub struct FnMusicStore {
    path: PathBuf,
    config: RwLock<FnMusicConfig>,
    last: RwLock<Option<ScanReport>>,
}

impl FnMusicStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("plugins.json");
        let config = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|root| serde_json::from_value::<FnMusicConfig>(root["fnmusic"].clone()).ok())
            .unwrap_or_default();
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
        if let Some(value) = payload.get("intervalMinutes").and_then(Value::as_u64) {
            next.interval_minutes = value;
        }
        if let Some(value) = payload.get("scanAll").and_then(Value::as_bool) {
            next.scan_all = value;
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
            "intervalMinutes": config.interval_minutes,
            "scanAll": config.scan_all,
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

    /// 触发扫描；`all` 为真时走全量扫描。
    pub async fn scan(&self, base: &str, token: &str, all: bool) -> Result<String, String> {
        let path = if all {
            "/shared-library/scan-all"
        } else {
            "/shared-library/scan"
        };
        let response = self
            .http
            .post(format!("{base}{path}"))
            .header("Cookie", format!("music-token={token}"))
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body("{}")
            .send()
            .await
            .map_err(|error| format!("请求扫描接口失败: {error}"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let value: Value = serde_json::from_str(&text).map_err(|_| {
            format!(
                "扫描响应不是 JSON（HTTP {status}）: {}",
                preview(&text)
            )
        })?;
        let code = value["code"].as_i64().unwrap_or(-1);
        if code != 0 {
            let message = value["msg"].as_str().unwrap_or("");
            if code == 120001 || status == reqwest::StatusCode::UNAUTHORIZED {
                return Err("token 已过期".to_string());
            }
            return Err(format!("扫描失败（HTTP {status}，code={code}）：{message}"));
        }
        Ok(if all {
            "已触发全量扫描".to_string()
        } else {
            "已触发增量扫描".to_string()
        })
    }
}

/// 登录后扫描；token 过期时重新登录再试一次。
pub async fn run_scan(config: &FnMusicConfig) -> Result<String, String> {
    let base = api_base(&config.base_url)?;
    let client = FnMusicClient::new()?;
    let token = client
        .login(&base, &config.username, &config.password)
        .await?;
    match client.scan(&base, &token, config.scan_all).await {
        Ok(message) => Ok(message),
        Err(error) if error.contains("token 已过期") => {
            let token = client
                .login(&base, &config.username, &config.password)
                .await?;
            client.scan(&base, &token, config.scan_all).await
        }
        Err(error) => Err(error),
    }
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
