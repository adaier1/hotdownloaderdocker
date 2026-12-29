//! 快手分享链接解析（只取音频）。
//!
//! 参考 `parse-video-py` 的 `KuaiShou`：短链先拿 302 与 Cookie，
//! `/fw/long-video/` 统一替换成 `/fw/photo/`，再从 `window.INIT_STATE` 取作品数据。
//! 若作品提供独立音乐地址则直接下载音频，否则把视频流交给 ffmpeg 提取音轨。

use serde_json::Value;

use super::{
    clean_text, extract_url, first_str, get_redirect, get_text, mobile_ua, pick_audio,
    AudioSource, VideoAudioInfo,
};
use crate::platforms::Platform;

pub async fn parse(input: &str) -> Result<VideoAudioInfo, String> {
    let share_url = extract_url(input).unwrap_or(input).trim();
    let parsed = reqwest::Url::parse(share_url).map_err(|_| "无效的快手链接".to_string())?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !(host == "v.kuaishou.com"
        || host.ends_with(".kuaishou.com")
        || host == "kuaishou.com"
        || host == "www.kuaishou.com")
    {
        return Err("不是支持的快手链接".into());
    }

    let (location, cookies) = get_redirect(
        Platform::Kuaishou,
        share_url,
        &[("Referer", "https://v.kuaishou.com/")],
    )
    .await?;
    let location = location.ok_or("快手短链未返回跳转地址")?;
    let location = location.replace("/fw/long-video/", "/fw/photo/");

    parse_located(&location, Some(&cookies)).await
}

/// 对已经跳转落地的作品页解析 INIT_STATE；短链和刷新共用。
async fn parse_located(location: &str, cookies: Option<&[String]>) -> Result<VideoAudioInfo, String> {
    let cookie_header = cookie_header(cookies);
    let mut headers: Vec<(&str, &str)> =
        vec![("Referer", "https://v.kuaishou.com/"), ("User-Agent", mobile_ua())];
    if !cookie_header.is_empty() {
        headers.push(("Cookie", cookie_header.as_str()));
    }
    let html = get_text(Platform::Kuaishou, &location, &headers).await?;
    let raw = super::script_after(&html, "window.INIT_STATE")
        .ok_or("未能从快手页面中找到作品数据")?;
    let state = super::loose_json(raw)?;

    let photo_data = state
        .as_object()
        .and_then(|map| {
            map.values()
                .find(|item| item["result"].is_number() && item["photo"].is_object())
        })
        .ok_or("快手作品数据无法识别")?;
    let result = photo_data["result"].as_i64().unwrap_or(0);
    if result != 1 {
        return Err(format!("获取快手作品信息失败（result={result}）"));
    }
    let photo = &photo_data["photo"];

    let candidates = audio_candidates(photo);
    let source = pick_audio(&candidates).ok_or("该快手作品没有可下载的音频")?;
    let cover = photo["coverUrls"]
        .as_array()
        .and_then(|list| list.first())
        .and_then(|item| item["url"].as_str())
        .unwrap_or("")
        .to_string();

    Ok(VideoAudioInfo {
        platform: Platform::Kuaishou,
        // 快手需要一个可复查的落地页地址；保存跳转后的 long/photo 链接。
        mid: location.to_string(),
        title: clean_text(first_str(photo, &["caption", "title"])),
        artist: clean_text(first_str(photo, &["userName", "user_name"])),
        cover_url: cover,
        source,
    })
}

/// 下载时重新打开落地页换取最新流地址。
pub(crate) async fn refresh(mid: &str, _prefer_direct: bool) -> Result<AudioSource, String> {
    let info = parse_located(mid, None).await?;
    Ok(info.source)
}

fn cookie_header(cookies: Option<&[String]>) -> String {
    cookies.map(|list| list.join("; ")).unwrap_or_default()
}

fn audio_candidates(photo: &Value) -> Vec<String> {
    let mut list = Vec::new();
    for key in ["musicUrl", "music_url", "audioUrl", "audio_url"] {
        if let Some(url) = photo[key].as_str() {
            list.push(url.to_string());
        }
    }
    for key in ["music", "audio"] {
        for field in ["playUrl", "play_url", "url"] {
            if let Some(url) = photo[key][field].as_str() {
                list.push(url.to_string());
            }
        }
    }
    if let Some(urls) = photo["mainMvUrls"].as_array() {
        for item in urls {
            if let Some(url) = item["url"].as_str() {
                list.push(url.to_string());
            }
        }
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_music_and_video_candidates() {
        let photo = serde_json::json!({
            "musicUrl": "https://example.com/music.mp3",
            "mainMvUrls": [{"url": "https://example.com/video.mp4"}]
        });
        let list = audio_candidates(&photo);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0], "https://example.com/music.mp3");
    }
}
