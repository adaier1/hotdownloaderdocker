//! 小米账号服务的 HTTP 客户端：请求头、Cookie、`&&&START&&&` 前缀和 serviceToken 换取。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use rand::Rng;
use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::session::Session;

pub const ACCOUNT: &str = "https://account.xiaomi.com";
pub const MINA: &str = "https://api2.mina.mi.com";
/// 账号服务在 `sid` 上区分：扫码用 `mijia`，换音箱令牌用 `micoapi`。
pub const QR_SID: &str = "mijia";
pub const MINA_SID: &str = "micoapi";
pub const SDK_VERSION: &str = "3.8.6";
/// 账号服务的 JSON 前面带这段前缀，不剥掉就无法解析。
pub const JSON_PREFIX: &str = "&&&START&&&";
/// `serviceLoginAuth2` 用这个码表示账号或密码不对。
pub const CODE_LOGIN_REFUSED: i64 = 70016;

const BODY_LIMIT: usize = 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(40);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// 网络或 TLS 层失败，稍后重试可能成功。
    Network,
    /// 登录态过期，需要重新扫码。
    Expired,
    /// 凭据被拒绝（密码错、passToken 失效）。
    Auth,
    /// 小米服务返回了非 0 的业务码。
    Upstream,
    /// 响应结构和预期不符，通常是接口变了。
    Protocol,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Network => "network",
            ErrorKind::Expired => "expired",
            ErrorKind::Auth => "auth",
            ErrorKind::Upstream => "upstream",
            ErrorKind::Protocol => "protocol",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Error {
    pub kind: ErrorKind,
    pub detail: String,
    /// 小米自己的业务码，没有时为 0。
    pub code: i64,
    /// 是否是超时。长轮询被挂到超时属于正常等待，调用方要能区分。
    pub timed_out: bool,
}

impl Error {
    pub fn new(kind: ErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            code: 0,
            timed_out: false,
        }
    }

    pub fn with_code(kind: ErrorKind, code: i64, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
            code,
            timed_out: false,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.detail)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

/// 一次原始响应。小米把关键信息放在 Cookie 与 Location 里，所以都留下来。
#[derive(Debug, Default)]
pub struct RawResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
    pub location: Option<String>,
    pub cookies: Vec<(String, String)>,
}

impl RawResponse {
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.cookies
            .iter()
            .find(|(key, value)| key == name && !value.is_empty() && value != "EXPIRED")
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub struct Client {
    http: reqwest::Client,
}

impl Client {
    pub fn new() -> Result<Self> {
        let http = reqwest::Client::builder()
            // 小米服务必须直连：宿主机的代理是给 GitHub 用的，走代理会连不上。
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            // 重定向自己跟：serviceToken 会在中间某次 302 的 Cookie 里出现。
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| Error::new(ErrorKind::Network, format!("创建 HTTP 客户端失败: {error}")))?;
        Ok(Self { http })
    }

    pub fn user_agent(device_id: &str) -> String {
        format!("Android-7.1.1-1.0.0-ONEPLUS A3010-136-{device_id} APP/xiaomi.smarthome APPV/62830")
    }

    pub async fn get(&self, url: &str, cookies: &[(&str, &str)], device_id: &str) -> Result<RawResponse> {
        self.send(reqwest::Method::GET, url, cookies, device_id, None, None)
            .await
    }

    /// 带独立超时的 GET，长轮询用：服务端会把请求挂住，不能套 40 秒的总超时。
    pub async fn get_with_timeout(
        &self,
        url: &str,
        cookies: &[(&str, &str)],
        device_id: &str,
        timeout: Duration,
    ) -> Result<RawResponse> {
        self.send(reqwest::Method::GET, url, cookies, device_id, None, Some(timeout))
            .await
    }

    pub async fn post_form(
        &self,
        url: &str,
        form: &[(&str, &str)],
        cookies: &[(&str, &str)],
        device_id: &str,
    ) -> Result<RawResponse> {
        self.send(reqwest::Method::POST, url, cookies, device_id, Some(form), None)
            .await
    }

    async fn send(
        &self,
        method: reqwest::Method,
        url: &str,
        cookies: &[(&str, &str)],
        device_id: &str,
        form: Option<&[(&str, &str)]>,
        timeout: Option<Duration>,
    ) -> Result<RawResponse> {
        let mut request = self
            .http
            .request(method, url)
            .header("User-Agent", Self::user_agent(device_id));
        if let Some(timeout) = timeout {
            request = request.timeout(timeout);
        }
        if !cookies.is_empty() {
            let header = cookies
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("; ");
            request = request.header("Cookie", header);
        }
        if let Some(form) = form {
            let body = form
                .iter()
                .map(|(key, value)| format!("{}={}", key, percent_encode(value)))
                .collect::<Vec<_>>()
                .join("&");
            request = request
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body);
        }

        let response = request
            .send()
            .await
            .map_err(|error| {
                let timed_out = error.is_timeout();
                let mut failure = Error::new(ErrorKind::Network, format!("请求小米失败: {error}"));
                failure.timed_out = timed_out;
                failure
            })?;

        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        let location = response
            .headers()
            .get("location")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        let cookies = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(parse_set_cookie)
            .collect();

        let body = response
            .bytes()
            .await
            .map_err(|error| Error::new(ErrorKind::Network, format!("读取小米响应失败: {error}")))?;
        if body.len() > BODY_LIMIT {
            return Err(Error::new(ErrorKind::Protocol, "小米响应体过大"));
        }

        Ok(RawResponse {
            status,
            content_type,
            body: body.to_vec(),
            location,
            cookies,
        })
    }

    /// 剥掉 `&&&START&&&` 前缀后解析 JSON。
    pub fn account_json(body: &[u8]) -> Result<Value> {
        let raw = String::from_utf8_lossy(body);
        let trimmed = raw.trim();
        let json = trimmed.strip_prefix(JSON_PREFIX).unwrap_or(trimmed).trim();
        if json.is_empty() {
            return Err(Error::new(ErrorKind::Protocol, "小米返回了空响应"));
        }
        serde_json::from_str(json).map_err(|_| {
            let preview: String = json.chars().take(120).collect();
            Error::new(ErrorKind::Protocol, format!("小米响应不是预期的 JSON: {preview}"))
        })
    }

    /// 用 passToken 换一份新的 serviceToken。
    ///
    /// 步骤：先向账号服务要 `location/ssecurity/nonce`，用 `sha1("nonce=…&ssecurity")`
    /// 签名后补到 location 上，再手动跟若干次重定向，从 Cookie 里取 `serviceToken`。
    pub async fn exchange(&self, session: &Session) -> Result<Session> {
        let mut next = session.clone();
        let mut cookies: Vec<(&str, &str)> = vec![
            ("passToken", next.pass_token.as_str()),
            ("userId", next.user_id.as_str()),
            ("deviceId", next.device_id.as_str()),
            ("sdkVersion", SDK_VERSION),
        ];
        if !next.c_user_id.is_empty() {
            cookies.push(("cUserId", next.c_user_id.as_str()));
        }
        let url = format!("{ACCOUNT}/pass/serviceLogin?sid={MINA_SID}&_json=true");
        let response = self.get(&url, &cookies, &next.device_id).await?;
        let value = Self::account_json(&response.body)?;

        let code = js_code(&value);
        if code != 0 {
            if code == CODE_LOGIN_REFUSED {
                return Err(Error::with_code(
                    ErrorKind::Auth,
                    code,
                    "登录凭据已失效，需要重新扫码",
                ));
            }
            return Err(Error::with_code(
                ErrorKind::Upstream,
                code,
                format!("换取音箱令牌失败：code {code} {}", js_str(&value, "desc")),
            ));
        }

        let location = js_str(&value, "location");
        let ssecurity = js_str(&value, "ssecurity");
        let nonce = js_str(&value, "nonce");
        if location.is_empty() || ssecurity.is_empty() || nonce.is_empty() {
            return Err(Error::new(
                ErrorKind::Protocol,
                "换取令牌的响应缺少 location / ssecurity / nonce",
            ));
        }
        if let Some(user_id) = non_empty(&[js_str(&value, "userId")]) {
            next.user_id = user_id;
        }
        // 账号服务可能轮换 passToken，以新的为准。
        if let Some(pass_token) = response.cookie("passToken") {
            next.pass_token = pass_token.to_string();
        }

        let signature = sign_nonce(&nonce, &ssecurity);
        let separator = if location.contains('?') { '&' } else { '?' };
        let mut target = format!(
            "{location}{separator}_userIdNeedEncrypt=true&clientSign={}",
            percent_encode(&signature)
        );

        let mut service_token = String::new();
        for _ in 0..10 {
            if target.is_empty() || !service_token.is_empty() {
                break;
            }
            let hop = self.get(&target, &[], &next.device_id).await?;
            if let Some(token) = hop.cookie("serviceToken") {
                service_token = token.to_string();
            }
            target = hop.location.unwrap_or_default();
        }
        if service_token.is_empty() {
            return Err(Error::new(
                ErrorKind::Protocol,
                "登录跳转链里没有拿到 serviceToken",
            ));
        }

        next.service_token = service_token;
        next.ssecurity = ssecurity;
        next.obtained_at = now_millis();
        Ok(next)
    }
}

/// `nonce=…&ssecurity` 的 SHA-1，再 base64（小米的 clientSign）。
pub fn sign_nonce(nonce: &str, ssecurity: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("nonce={nonce}&{ssecurity}").as_bytes());
    BASE64.encode(hasher.finalize())
}

/// 只编码表单与查询串里会出问题的字符；base64 只有 `+ / =` 需要处理。
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn parse_set_cookie(raw: &str) -> Option<(String, String)> {
    let pair = raw.split(';').next()?;
    let (name, value) = pair.split_once('=')?;
    Some((name.trim().to_string(), value.trim().to_string()))
}

pub fn js_str(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

pub fn js_code(value: &Value) -> i64 {
    match value.get("code") {
        Some(Value::Number(number)) => number.as_i64().unwrap_or(-1),
        Some(Value::String(text)) => text.parse().unwrap_or(-1),
        _ => -1,
    }
}

pub fn non_empty(values: &[String]) -> Option<String> {
    values.iter().find(|value| !value.is_empty()).cloned()
}

/// 账号只显示首尾各两位，避免把完整小米 ID 写进日志与页面。
pub fn mask_user_id(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 4 {
        return "****".to_string();
    }
    let head: String = chars.iter().take(2).collect();
    let tail: String = chars.iter().skip(chars.len() - 2).collect();
    format!("{head}****{tail}")
}

pub fn new_device_id() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_account_json_prefix() {
        let body = br#"&&&START&&&{"code":0,"userId":"12345"}"#;
        let value = Client::account_json(body).unwrap();
        assert_eq!(js_str(&value, "userId"), "12345");
        assert_eq!(js_code(&value), 0);
    }

    #[test]
    fn accepts_plain_json_too() {
        let value = Client::account_json(br#"{"code":0}"#).unwrap();
        assert_eq!(js_code(&value), 0);
    }

    #[test]
    fn rejects_empty_and_garbage() {
        assert!(Client::account_json(b"").is_err());
        assert!(Client::account_json(b"&&&START&&&").is_err());
        assert!(Client::account_json(b"<html>oops</html>").is_err());
    }

    #[test]
    fn client_sign_matches_the_go_implementation() {
        // `printf 'nonce=abc&ssec' | openssl dgst -sha1 -binary | base64`
        // 与 Go 端 sha1.Sum(...) 后 base64 编码必须一致。
        let sign = sign_nonce("abc", "ssec");
        assert_eq!(sign, "tco2wNP7orujpNc4rrRDp5CF4WE=");
    }

    #[test]
    fn masks_user_id() {
        assert_eq!(mask_user_id("1234567890"), "12****90");
        assert_eq!(mask_user_id("123"), "****");
    }

    #[test]
    fn set_cookie_keeps_only_name_and_value() {
        let parsed = parse_set_cookie("serviceToken=abc123; Path=/; HttpOnly").unwrap();
        assert_eq!(parsed, ("serviceToken".to_string(), "abc123".to_string()));
    }

    #[test]
    fn device_id_is_32_hex_chars() {
        let id = new_device_id();
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }
}
