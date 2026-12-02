//! 音箱播放控制：状态回读、暂停/停止、音量、推送音频地址。
//!
//! 全部走 Mina 的 `/remote/ubus` 中转：一次性把「哪台设备、哪个方法、什么参数」交给云端，
//! 由云端转给音箱。接口形态参考 TrackFerry `internal/xiaomi/player.go`（Apache-2.0），
//! 上游是 songloft-plugin-miot 与 xiaomusic。
//!
//! 关键点：LX06 这类型号不认 `player_play_url`，必须走 `player_play_music`，并且要带一个
//! 固定的 `audio_id`——播放状态会把这个 id 回显出来，据此可以判断「现在放的是不是我们的流」。

use serde::Deserialize;
use serde_json::{json, Value};

use crate::client::{new_device_id, Client, Error, ErrorKind, MINA};
use crate::session::{Session, SessionStore};

/// 推送时使用的封面 id，同时充当「这是我们的流」的标记。
pub const OUR_AUDIO_ID: &str = "1732418460077549";
/// 小米音乐接口的渠道 id，固定值。
const MUSIC_CP_ID: &str = "355454500";

/// 只认 `player_play_url` 之外的音乐接口的型号。
const MUSIC_API_MODELS: &[&str] = &[
    "X08C", "X08E", "X8S", "X8F", "X4B", "LX05", "OH11", "OH2", "OH2P", "X6A", "LX04", "L05B",
    "L05C", "LX06", "L06A", "X08A", "X10A", "L15A", "L16A", "L17A",
];

/// 该型号是否要用 `player_play_music` 推送。
pub fn uses_music_api(hardware: &str) -> bool {
    MUSIC_API_MODELS
        .iter()
        .any(|model| model.eq_ignore_ascii_case(hardware))
}

/// 一次播放状态回读。
#[derive(Clone, Debug, Default)]
pub struct PlayStatus {
    /// 0 停止、1 播放、2 暂停。
    pub status: i64,
    /// 读不到时为 None，不要当成 0 用。
    pub volume: Option<i64>,
    pub audio_id: String,
    /// 毫秒，读不到为 -1。
    pub position: i64,
    pub duration: i64,
}

impl PlayStatus {
    pub fn playing(&self) -> bool {
        self.status == 1
    }

    /// 现在放的确实是我们的流（靠 audio_id 认）。
    pub fn ours(&self) -> bool {
        self.audio_id == OUR_AUDIO_ID
    }

    /// 有媒体在放，而不是小爱在说话。
    pub fn has_media(&self) -> bool {
        !self.audio_id.is_empty()
            || (self.playing() || self.status == 2) && (self.duration > 0 || self.position > 0)
    }
}

/// 调一次 ubus，返回音箱自己的回包。
async fn ubus(
    client: &Client,
    session: &Session,
    device_id: &str,
    method: &str,
    message: Value,
) -> Result<Value, Error> {
    let request_id = format!("app_ios_{}", &new_device_id()[..30]);
    let payload = message.to_string();
    let form = [
        ("deviceId", device_id.to_string()),
        ("path", "mediaplayer".to_string()),
        ("method", method.to_string()),
        ("message", payload),
        ("requestId", request_id),
    ];
    let fields: Vec<(&str, &str)> = form
        .iter()
        .map(|(key, value)| (*key, value.as_str()))
        .collect();
    let cookies = [
        ("userId", session.user_id.as_str()),
        ("serviceToken", session.service_token.as_str()),
    ];
    let response = client
        .post_form(&format!("{MINA}/remote/ubus"), &fields, &cookies, &session.device_id)
        .await?;
    if response.status == 401 {
        return Err(Error::new(ErrorKind::Auth, "音箱接口拒绝了令牌"));
    }
    if response.status >= 400 {
        return Err(Error::new(
            ErrorKind::Upstream,
            format!("{method} 返回 HTTP {}", response.status),
        ));
    }
    let body: Value = serde_json::from_slice(&response.body).map_err(|_| {
        Error::new(ErrorKind::Protocol, format!("{method} 的回包不是 JSON"))
    })?;
    let code = body.get("code").and_then(Value::as_i64).unwrap_or(0);
    if code != 0 {
        let message = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default();
        return Err(Error::with_code(
            ErrorKind::Upstream,
            code,
            format!("{method}: code {code} {message}"),
        ));
    }
    let data = body.get("data").cloned().unwrap_or(Value::Null);
    // data 里再带一个非 0 code，说明音箱收到了但拒绝执行（例如离线）。
    if let Some(inner) = data.get("code").and_then(Value::as_i64) {
        if inner != 0 {
            return Err(Error::with_code(
                ErrorKind::Upstream,
                inner,
                format!("{method}: 音箱拒绝执行 code {inner}"),
            ));
        }
    }
    Ok(data)
}

/// 读播放状态。`data.info` 是一段被转义的 JSON 字符串。
pub async fn play_status(
    client: &Client,
    session: &Session,
    device_id: &str,
) -> Result<PlayStatus, Error> {
    let data = ubus(client, session, device_id, "player_get_play_status", json!({})).await?;
    let info = data.get("info").and_then(Value::as_str).unwrap_or_default();
    if info.is_empty() {
        return Err(Error::new(ErrorKind::Protocol, "播放状态缺少 info"));
    }
    #[derive(Deserialize)]
    struct Info {
        status: Option<i64>,
        volume: Option<i64>,
        play_song_detail: Option<Detail>,
    }
    #[derive(Deserialize)]
    struct Detail {
        #[serde(default)]
        audio_id: Value,
        position: Option<i64>,
        #[serde(default)]
        duration: i64,
    }
    let parsed: Info = serde_json::from_str(info)
        .map_err(|_| Error::new(ErrorKind::Protocol, "播放状态不是预期结构"))?;
    let status = parsed
        .status
        .ok_or_else(|| Error::new(ErrorKind::Protocol, "播放状态缺少 status"))?;
    let mut out = PlayStatus {
        status,
        volume: parsed.volume,
        position: -1,
        ..Default::default()
    };
    if let Some(detail) = parsed.play_song_detail {
        out.audio_id = match detail.audio_id {
            Value::String(text) => text,
            Value::Number(number) => number.to_string(),
            _ => String::new(),
        };
        out.position = detail.position.unwrap_or(-1);
        out.duration = detail.duration;
    }
    Ok(out)
}

/// 暂停 / 继续 / 停止。
pub async fn player_op(
    client: &Client,
    session: &Session,
    device_id: &str,
    action: &str,
) -> Result<(), Error> {
    ubus(
        client,
        session,
        device_id,
        "player_play_operation",
        json!({ "action": action, "media": "app_ios" }),
    )
    .await
    .map(|_| ())
}

/// 设音量（0–100）。
pub async fn set_volume(
    client: &Client,
    session: &Session,
    device_id: &str,
    volume: i64,
) -> Result<(), Error> {
    let volume = volume.clamp(0, 100);
    ubus(
        client,
        session,
        device_id,
        "player_set_volume",
        json!({ "volume": volume, "media": "app_ios" }),
    )
    .await
    .map(|_| ())
}

/// 推一个音频地址给音箱，按型号自动选接口。
pub async fn play_url(
    client: &Client,
    session: &Session,
    device_id: &str,
    hardware: &str,
    url: &str,
) -> Result<(), Error> {
    if !uses_music_api(hardware) {
        return ubus(
            client,
            session,
            device_id,
            "player_play_url",
            json!({ "url": url, "type": 2, "media": "app_ios" }),
        )
        .await
        .map(|_| ());
    }
    // 音乐接口要一整棵播放列表；REPLACE_ALL 会把小爱排队的内容全部替换掉。
    let music = json!({
        "payload": {
            "audio_type": "",
            "audio_items": [{
                "item_id": {
                    "audio_id": OUR_AUDIO_ID,
                    "cp": { "album_id": "-1", "episode_index": 0, "id": MUSIC_CP_ID, "name": "xiaowei" }
                },
                "stream": { "url": url }
            }],
            "list_params": { "listId": "-1", "loadmore_offset": 0, "origin": "xiaowei", "type": "MUSIC" }
        },
        "play_behavior": "REPLACE_ALL"
    });
    ubus(
        client,
        session,
        device_id,
        "player_play_music",
        json!({ "startaudioid": OUR_AUDIO_ID, "music": music.to_string() }),
    )
    .await
    .map(|_| ())
}

/// 让音箱说一句话（调试与失败播报用）。
pub async fn speak(
    client: &Client,
    session: &Session,
    device_id: &str,
    text: &str,
) -> Result<(), Error> {
    ubus(
        client,
        session,
        device_id,
        "mibrain.text_to_speech",
        json!({ "text": text, "save": 0 }),
    )
    .await
    .map(|_| ())
}

/// 带令牌续期的四个包装：401 时换一次新的 serviceToken 再试。
impl SessionStore {
    pub async fn play_status(&self, device_id: &str) -> Result<PlayStatus, Error> {
        let session = self.require_session()?;
        match play_status(self.client(), &session, device_id).await {
            Err(error) if error.kind == ErrorKind::Auth => {
                let renewed = self.renew(&session).await?;
                play_status(self.client(), &renewed, device_id).await
            }
            other => other,
        }
    }

    pub async fn player_op(&self, device_id: &str, action: &str) -> Result<(), Error> {
        let session = self.require_session()?;
        match player_op(self.client(), &session, device_id, action).await {
            Err(error) if error.kind == ErrorKind::Auth => {
                let renewed = self.renew(&session).await?;
                player_op(self.client(), &renewed, device_id, action).await
            }
            other => other,
        }
    }

    pub async fn set_volume(&self, device_id: &str, volume: i64) -> Result<(), Error> {
        let session = self.require_session()?;
        match set_volume(self.client(), &session, device_id, volume).await {
            Err(error) if error.kind == ErrorKind::Auth => {
                let renewed = self.renew(&session).await?;
                set_volume(self.client(), &renewed, device_id, volume).await
            }
            other => other,
        }
    }

    pub async fn play_url(&self, device_id: &str, hardware: &str, url: &str) -> Result<(), Error> {
        let session = self.require_session()?;
        match play_url(self.client(), &session, device_id, hardware, url).await {
            Err(error) if error.kind == ErrorKind::Auth => {
                let renewed = self.renew(&session).await?;
                play_url(self.client(), &renewed, device_id, hardware, url).await
            }
            other => other,
        }
    }

    fn require_session(&self) -> Result<Session, Error> {
        self.session()
            .ok_or_else(|| Error::new(ErrorKind::Auth, "尚未关联小米账号"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_api_models_are_case_insensitive() {
        assert!(uses_music_api("LX06"));
        assert!(uses_music_api("lx06"));
        assert!(uses_music_api("OH2P"));
        assert!(!uses_music_api("UNKNOWN"));
        assert!(!uses_music_api(""));
    }

    #[test]
    fn our_stream_is_recognised_by_audio_id() {
        let ours = PlayStatus {
            status: 1,
            audio_id: OUR_AUDIO_ID.to_string(),
            ..Default::default()
        };
        assert!(ours.ours());
        assert!(ours.playing());
        let xiaoai = PlayStatus {
            status: 1,
            audio_id: "999".to_string(),
            duration: 1000,
            ..Default::default()
        };
        assert!(!xiaoai.ours());
        assert!(xiaoai.has_media());
    }
}
