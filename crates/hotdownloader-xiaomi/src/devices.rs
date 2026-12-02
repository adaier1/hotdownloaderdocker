//! 账号下的音箱列表。
//!
//! 只有 `api2.mina.mi.com/admin/v2/device_list` 这一条路。`master=1` 与不带参数
//! 在不同账号上返回的条数不一样，所以两种都试，谁先给出非空结果就用谁。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{new_device_id, now_millis, Client, Error, ErrorKind, MINA};
use crate::session::Session;

/// Mina 设备列表里我们真正用得到的那几个字段。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Speaker {
    #[serde(rename = "deviceID")]
    pub device_id: String,
    pub name: String,
    pub alias: String,
    pub model: String,
    pub hardware: String,
    #[serde(rename = "miotDID")]
    pub miot_did: String,
    /// `online` / `offline`。
    pub presence: String,
}

impl Speaker {
    /// 页面优先显示用户自己起的名字，没起过才退回型号名。
    pub fn display_name(&self) -> &str {
        if !self.alias.is_empty() {
            &self.alias
        } else if !self.name.is_empty() {
            &self.name
        } else {
            &self.model
        }
    }

    pub fn online(&self) -> bool {
        self.presence.eq_ignore_ascii_case("online")
    }
}

/// 一次读取音箱的结果。
///
/// 「登录成功但一台都没有」有好几种原因（账号真空、令牌过期、网络故障），
/// 合并成一个空列表会让用户没法判断，所以这里分情况记录。
#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    /// Unix 毫秒时间戳。
    pub at: u64,
    /// `ok` / `empty` / `relinkRequired` / `error`。
    pub outcome: String,
    pub count: usize,
    /// 是哪种列表答复的：`default` 或 `master`。
    pub variant: String,
    pub error: String,
    pub error_kind: String,
}

impl SyncReport {
    pub fn ok(count: usize, variant: &str) -> Self {
        Self {
            at: now_millis(),
            outcome: "ok".into(),
            count,
            variant: variant.into(),
            ..Default::default()
        }
    }

    pub fn empty() -> Self {
        Self {
            at: now_millis(),
            outcome: "empty".into(),
            ..Default::default()
        }
    }

    pub fn failed(error: &Error, relink: bool) -> Self {
        Self {
            at: now_millis(),
            outcome: if relink { "relinkRequired" } else { "error" }.into(),
            error: error.detail.clone(),
            error_kind: error.kind.as_str().into(),
            ..Default::default()
        }
    }
}

/// 读一次指定变体的音箱列表。
pub async fn list(client: &Client, session: &Session, master: bool) -> Result<Vec<Speaker>, Error> {
    let mut query = String::new();
    if master {
        query.push_str("master=1&");
    }
    query.push_str(&format!(
        "requestId=app_android_{}",
        &new_device_id()[..24]
    ));
    let url = format!("{MINA}/admin/v2/device_list?{query}");
    let cookies = [
        ("userId", session.user_id.as_str()),
        ("serviceToken", session.service_token.as_str()),
        ("channel", "MI_APP_STORE"),
    ];
    let response = client.get(&url, &cookies, &session.device_id).await?;
    if response.status == 401 {
        return Err(Error::new(ErrorKind::Auth, "音箱服务拒绝了令牌"));
    }
    if response.status >= 400 {
        return Err(Error::new(
            ErrorKind::Upstream,
            format!("音箱列表返回 HTTP {}", response.status),
        ));
    }
    parse_device_list(&response.body)
}

/// 解析 device_list 响应。
///
/// 用 `Value` 逐字段取值而不是直接反序列化成结构体：小米在不同型号、不同固件上
/// 会把同一字段返成字符串、数字或 null（`presence`、`miotDID` 都见过），
/// 严格类型会让整份列表解析失败，一条音箱都读不出来。
pub fn parse_device_list(body: &[u8]) -> Result<Vec<Speaker>, Error> {
    let envelope: Value = serde_json::from_slice(body).map_err(|_| {
        let preview: String = String::from_utf8_lossy(body).chars().take(120).collect();
        Error::new(ErrorKind::Protocol, format!("音箱列表不是 JSON: {preview}"))
    })?;
    let code = envelope
        .get("code")
        .and_then(|value| value.as_i64().or_else(|| value.as_str()?.parse().ok()))
        .unwrap_or(0);
    if code != 0 {
        let message = envelope
            .get("message")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        return Err(Error::with_code(
            ErrorKind::Upstream,
            code,
            format!("音箱列表 code {code} {message}"),
        ));
    }
    let Some(data) = envelope.get("data").and_then(|value| value.as_array()) else {
        let preview: String = String::from_utf8_lossy(body).chars().take(120).collect();
        return Err(Error::new(
            ErrorKind::Protocol,
            format!("音箱列表缺少 data 数组: {preview}"),
        ));
    };
    Ok(data.iter().map(parse_speaker).collect())
}

fn parse_speaker(value: &Value) -> Speaker {
    Speaker {
        device_id: text(value, "deviceID"),
        name: text(value, "name"),
        alias: text(value, "alias"),
        model: text(value, "model"),
        hardware: text(value, "hardware"),
        miot_did: text(value, "miotDID"),
        presence: text(value, "presence"),
    }
}

/// 把任意标量读成字符串；null、缺失、对象都当作空串。
fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

/// 两种变体都试一遍，返回第一份非空结果。
pub async fn list_any(client: &Client, session: &Session) -> Result<(Vec<Speaker>, &'static str), Error> {
    let mut first_error: Option<Error> = None;
    for (variant, master) in [("default", false), ("master", true)] {
        match list(client, session, master).await {
            Ok(speakers) if !speakers.is_empty() => return Ok((speakers, variant)),
            Ok(_) => {}
            Err(error) => {
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
    }
    match first_error {
        // 两种都失败：把第一个错误报出去，别假装账号是空的。
        Some(error) => Err(error),
        None => Ok((Vec::new(), "default")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_prefers_alias() {
        let mut speaker = Speaker {
            name: "小爱音箱".into(),
            alias: "客厅".into(),
            ..Default::default()
        };
        assert_eq!(speaker.display_name(), "客厅");
        speaker.alias.clear();
        assert_eq!(speaker.display_name(), "小爱音箱");
    }

    #[test]
    fn parses_device_list_envelope() {
        let raw = r#"{"code":0,"message":"Success","data":[{"deviceID":"abc","name":"x","alias":"客厅","model":"LX06","hardware":"LX06","miotDID":"123","presence":"online","serialNumber":"23948/A0XV"}]}"#;
        let speakers = parse_device_list(raw.as_bytes()).unwrap();
        assert_eq!(speakers.len(), 1);
        assert_eq!(speakers[0].device_id, "abc");
        assert_eq!(speakers[0].miot_did, "123");
        assert!(speakers[0].online());
    }

    #[test]
    fn tolerates_non_string_fields() {
        // 实机上见过 presence 是数字、miotDID 是 null，严格类型会整份列表解析失败。
        let raw = r#"{"code":0,"data":[{"deviceID":123456,"alias":null,"presence":1,"model":"L05B"}]}"#;
        let speakers = parse_device_list(raw.as_bytes()).unwrap();
        assert_eq!(speakers.len(), 1);
        assert_eq!(speakers[0].device_id, "123456");
        assert_eq!(speakers[0].alias, "");
        assert_eq!(speakers[0].presence, "1");
    }

    #[test]
    fn reports_empty_list_and_errors() {
        let empty = parse_device_list(br#"{"code":0,"message":"Success","data":[]}"#).unwrap();
        assert!(empty.is_empty());

        let refused = parse_device_list(br#"{"code":1000,"message":"no permission"}"#);
        assert_eq!(refused.unwrap_err().code, 1000);

        let broken = parse_device_list(b"<html>oops</html>");
        assert_eq!(broken.unwrap_err().kind, ErrorKind::Protocol);
    }
}
