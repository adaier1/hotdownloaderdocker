//! 音箱的对话记录。
//!
//! 用户在音箱前说的每句话，小爱都会在云端留一条记录（识别文本 + 回答）。这是
//! 「语音点歌」的唯一信号源：没有推送通道，只能靠读记录知道用户说了什么。
//!
//! 接口：`userprofile.mina.mi.com/device_profile/v2/conversation`，
//! 响应里的 `data` 是一段**被转义的 JSON 字符串**，要二次解析。

use serde::Deserialize;
use serde_json::Value;

use crate::client::{now_millis, Client, Error, ErrorKind};
use crate::session::Session;

/// 小米在读取过于频繁时偶发返回这个业务码，重读即可，不是限流。
pub const CODE_HICCUP: i64 = 999;

const USER_PROFILE: &str = "https://userprofile.mina.mi.com";

#[derive(Clone, Debug, Default)]
pub struct Conversation {
    /// 云端请求 ID，用来判断是不是同一条；个别固件不给，退化成时间+文本去重。
    pub request_id: String,
    /// 识别时间，Unix 毫秒（小米的钟）。
    pub at: i64,
    pub query: String,
    pub answer: String,
    /// 回答类型，例如 `TTS`、`AUDIO`（是否念出来 / 是否开始播放）。
    pub answer_types: Vec<String>,
}

impl Conversation {
    /// 去重键：优先用云端 ID，没有就用「时间 + 文本」。
    pub fn key(&self) -> String {
        if !self.request_id.is_empty() {
            return self.request_id.clone();
        }
        format!("{}|{}", self.at, self.query)
    }

    /// 小爱是否真的开始放音频了（`AUDIO`），而不是只回一句话。
    pub fn started_audio(&self) -> bool {
        self.answer_types
            .iter()
            .any(|kind| kind.eq_ignore_ascii_case("AUDIO"))
    }
}

/// 读一台音箱最近的对话，新的在前。
///
/// `hardware` 是设备型号（例如 LX06），小米用它区分固件的记录格式。
pub async fn conversations(
    client: &Client,
    session: &Session,
    device_id: &str,
    hardware: &str,
    limit: u32,
) -> Result<Vec<Conversation>, Error> {
    if device_id.is_empty() {
        return Err(Error::new(ErrorKind::Protocol, "缺少音箱 ID"));
    }
    let limit = limit.clamp(1, 50);
    let url = format!(
        "{USER_PROFILE}/device_profile/v2/conversation?source=dialogu&hardware={}&timestamp={}&limit={limit}",
        percent(hardware),
        now_millis()
    );
    let cookies = [
        ("userId", session.user_id.as_str()),
        ("serviceToken", session.service_token.as_str()),
        ("deviceId", device_id),
    ];
    let response = client.get(&url, &cookies, &session.device_id).await?;
    if response.status == 401 {
        return Err(Error::new(ErrorKind::Auth, "对话接口拒绝了令牌"));
    }
    if response.status >= 400 {
        return Err(Error::new(
            ErrorKind::Upstream,
            format!("对话接口返回 HTTP {}", response.status),
        ));
    }
    parse_conversations(&response.body, limit)
}

/// 解析响应。`data` 是转义的 JSON 字符串，不是对象。
pub fn parse_conversations(body: &[u8], limit: u32) -> Result<Vec<Conversation>, Error> {
    #[derive(Deserialize)]
    struct Envelope {
        code: i64,
        #[serde(default)]
        message: String,
        /// 出错时小米会返回 `"data": null`，用 String 会直接反序列化失败，
        /// 于是连业务码都丢了——所以这里必须是 Option。
        #[serde(default)]
        data: Option<String>,
    }
    let envelope: Envelope = serde_json::from_slice(body).map_err(|_| {
        let preview: String = String::from_utf8_lossy(body).chars().take(120).collect();
        Error::new(ErrorKind::Protocol, format!("对话记录不是预期结构: {preview}"))
    })?;
    if envelope.code != 0 {
        return Err(Error::with_code(
            ErrorKind::Upstream,
            envelope.code,
            format!("对话记录 code {} {}", envelope.code, envelope.message),
        ));
    }
    let Some(data) = envelope.data.filter(|text| !text.is_empty()) else {
        return Ok(Vec::new());
    };

    let root: Value = serde_json::from_str(&data)
        .map_err(|_| Error::new(ErrorKind::Protocol, "对话记录的 data 不是 JSON"))?;
    let Some(records) = root.get("records").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    for record in records.iter().take(limit as usize) {
        let query = text(record, "query");
        if query.trim().is_empty() {
            // 有些记录只有小爱的播报、没有识别文本（比如音乐开始播放的事件），跳过。
            continue;
        }
        let mut answer = String::new();
        let mut answer_types = Vec::new();
        if let Some(answers) = record.get("answers").and_then(Value::as_array) {
            for item in answers {
                if let Some(kind) = item.get("type").and_then(Value::as_str) {
                    if !kind.is_empty() {
                        answer_types.push(kind.to_string());
                    }
                }
                if answer.is_empty() {
                    if let Some(spoken) = item
                        .get("tts")
                        .and_then(|tts| tts.get("text"))
                        .and_then(Value::as_str)
                    {
                        answer = spoken.trim().to_string();
                    }
                }
            }
        }
        out.push(Conversation {
            request_id: text(record, "requestId"),
            at: record.get("time").and_then(Value::as_i64).unwrap_or(0),
            query: query.trim().to_string(),
            answer,
            answer_types,
        });
    }
    Ok(out)
}

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn percent(value: &str) -> String {
    crate::client::percent_encode(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{"code":0,"message":"Success","data":"{\"records\":[{\"requestId\":\"r1\",\"time\":1796130000000,\"query\":\"播放周杰伦的稻香\",\"answers\":[{\"type\":\"TTS\",\"tts\":{\"text\":\"好的，为你播放稻香\"}},{\"type\":\"AUDIO\"}]},{\"requestId\":\"r2\",\"time\":1796129000000,\"query\":\"现在几点\",\"answers\":[{\"type\":\"TTS\",\"tts\":{\"text\":\"现在是晚上十点\"}}]}]}"}"#;

    #[test]
    fn parses_double_encoded_records() {
        let records = parse_conversations(SAMPLE.as_bytes(), 10).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].query, "播放周杰伦的稻香");
        assert_eq!(records[0].answer, "好的，为你播放稻香");
        assert!(records[0].started_audio());
        assert_eq!(records[0].key(), "r1");
        assert!(!records[1].started_audio());
    }

    #[test]
    fn empty_data_means_no_records() {
        let body = br#"{"code":0,"message":"","data":""}"#;
        assert!(parse_conversations(body, 10).unwrap().is_empty());
    }

    #[test]
    fn hiccup_code_is_surfaced_with_its_number() {
        let body = br#"{"code":999,"message":"","data":null}"#;
        let error = parse_conversations(body, 10).unwrap_err();
        assert_eq!(error.code, CODE_HICCUP);
        assert_eq!(error.kind, ErrorKind::Upstream);
    }

    #[test]
    fn records_without_query_are_skipped() {
        let body = r#"{"code":0,"data":"{\"records\":[{\"requestId\":\"x\",\"time\":1,\"query\":\"\",\"answers\":[{\"type\":\"AUDIO\"}]}]}"}"#;
        assert!(parse_conversations(body.as_bytes(), 10).unwrap().is_empty());
    }

    #[test]
    fn falls_back_to_time_and_text_for_dedup_key() {
        let body = r#"{"code":0,"data":"{\"records\":[{\"time\":123,\"query\":\"下一首\"}]}"}"#;
        let records = parse_conversations(body.as_bytes(), 10).unwrap();
        assert_eq!(records[0].key(), "123|下一首");
    }
}
