//! 小红书视频笔记解析（只取音频）。
//!
//! 参考 `parse-video-py` 的 `RedBook`：强制移动端 UA，从页面
//! `window.__INITIAL_STATE__` 中读取视频流；纯图文笔记直接拒绝，不下载图片。

use serde_json::Value;

use super::{
    clean_text, extract_url, first_str, get_text, mobile_ua, pick_audio, script_after,
    AudioSource, VideoAudioInfo,
};
use crate::platforms::Platform;

pub async fn parse(input: &str) -> Result<VideoAudioInfo, String> {
    let share_url = extract_url(input).unwrap_or(input).trim();
    let parsed = reqwest::Url::parse(share_url).map_err(|_| "无效的小红书链接".to_string())?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host);
    if !(matches!(bare, "xiaohongshu.com" | "xhslink.com" | "xhslink.cn")
        || host.ends_with(".xiaohongshu.com"))
    {
        return Err("不是支持的小红书链接".into());
    }

    let html = get_text(Platform::Redbook, share_url, &[("User-Agent", mobile_ua())]).await?;
    let raw = script_after(&html, "window.__INITIAL_STATE__")
        .ok_or("未能从小红书页面中找到笔记数据")?;
    let state = loose_state(raw)?;
    let data = note_data(&state).ok_or("小红书笔记已失效或需要登录")?;

    let stream = &data["video"]["media"]["stream"];
    let mut candidates = Vec::new();
    for codec in ["h265", "h264"] {
        for item in stream[codec].as_array().into_iter().flatten() {
            for key in ["masterUrl", "backupUrls", "url"] {
                if let Some(url) = item[key].as_str() {
                    candidates.push(url.to_string());
                }
            }
        }
    }
    let source = pick_audio(&candidates).ok_or("该小红书内容是图文笔记，没有可提取的音频")?;

    let cover = data["imageList"]
        .as_array()
        .and_then(|list| list.first())
        .map(|item| first_str(item, &["urlDefault", "url"]))
        .unwrap_or("")
        .to_string();
    let user = &data["user"];
    Ok(VideoAudioInfo {
        platform: Platform::Redbook,
        mid: share_url.to_string(),
        title: clean_text(first_str(&data, &["title", "desc"])),
        artist: clean_text(first_str(user, &["nickname", "nickName"])),
        cover_url: cover,
        source,
    })
}

pub(crate) async fn refresh(mid: &str, _prefer_direct: bool) -> Result<AudioSource, String> {
    let info = parse(mid).await?;
    Ok(info.source)
}

fn loose_state(raw: &str) -> Result<Value, String> {
    super::loose_json(raw)
}

fn note_data(state: &Value) -> Option<Value> {
    if let Some(note) = state["noteData"]["data"]["noteData"].as_object() {
        return Some(Value::Object(note.clone()));
    }
    let note = &state["note"];
    let note_id = note["currentNoteId"].as_str().unwrap_or("");
    if note_id.is_empty() || note_id == "undefined" {
        return None;
    }
    note["noteDetailMap"][note_id]["note"].as_object().map(|map| Value::Object(map.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mobile_and_desktop_initial_state() {
        let mobile = serde_json::json!({
            "noteData": {"data": {"noteData": {"title": "现场", "user": {"nickName": "作者"}}}}
        });
        assert_eq!(first_str(&note_data(&mobile).unwrap(), &["title"]), "现场");
        let desktop = serde_json::json!({
            "note": {
                "currentNoteId": "abc",
                "noteDetailMap": {"abc": {"note": {"title": "桌面"}}}
            }
        });
        assert_eq!(first_str(&note_data(&desktop).unwrap(), &["title"]), "桌面");
    }
}
