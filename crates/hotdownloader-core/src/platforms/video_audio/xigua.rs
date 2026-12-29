//! 西瓜视频分享链接解析（只取音频）。
//!
//! 参考 `parse-video-py` 的 `XiGua`：短链先跟随跳转取 video_id，
//! 再请求 `m.ixigua.com/douyin/share/video/{id}` 并从 `window._ROUTER_DATA`
//! 中取音频或视频流。

use serde_json::Value;

use super::{
    clean_text, extract_url, first_str, get_redirect, get_text, last_path_segment, loose_json,
    mobile_ua, pick_audio, script_after, url_list, AudioSource, VideoAudioInfo,
};
use crate::platforms::Platform;

const SHARE_PAGE: &str = "https://m.ixigua.com/douyin/share/video/{id}?aweme_type=107&schema_type=1&utm_source=copy&utm_campaign=client_share&utm_medium=android&app=aweme";

pub async fn parse(input: &str) -> Result<VideoAudioInfo, String> {
    let share_url = extract_url(input).unwrap_or(input).trim();
    let parsed = reqwest::Url::parse(share_url).map_err(|_| "无效的西瓜视频链接".to_string())?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host);
    let video_id = if matches!(bare, "ixigua.com" | "m.ixigua.com") {
        last_path_segment(share_url)
    } else if bare == "v.ixigua.com" {
        let (location, _) = get_redirect(
            Platform::Xigua,
            share_url,
            &[("User-Agent", mobile_ua())],
        )
        .await?;
        location.and_then(|url| last_path_segment(&url))
    } else {
        return Err("不是支持的西瓜视频链接".into());
    };
    let video_id = video_id.ok_or("未能从西瓜视频链接中提取视频 ID")?;
    let data = fetch_item(&video_id).await?;
    from_item(&video_id, &data)
}

fn from_item(video_id: &str, data: &Value) -> Result<VideoAudioInfo, String> {
    let mut candidates = url_list(&data["music"]["play_url"]["url_list"]);
    candidates.extend(
        url_list(&data["video"]["play_addr"]["url_list"])
            .into_iter()
            .map(|url| url.replace("playwm", "play")),
    );
    let source = pick_audio(&candidates).ok_or("西瓜视频未返回可下载的音频")?;
    let cover = url_list(&data["video"]["cover"]["url_list"])
        .into_iter()
        .next()
        .unwrap_or_default();
    let author = &data["author"];
    Ok(VideoAudioInfo {
        platform: Platform::Xigua,
        mid: video_id.to_string(),
        title: clean_text(first_str(data, &["desc", "title"])),
        artist: clean_text(first_str(author, &["nickname", "unique_id"])),
        cover_url: cover,
        source,
    })
}

async fn fetch_item(video_id: &str) -> Result<Value, String> {
    let url = SHARE_PAGE.replace("{id}", video_id);
    let html = get_text(Platform::Xigua, &url, &[("User-Agent", mobile_ua())]).await?;
    let raw = script_after(&html, "window._ROUTER_DATA")
        .ok_or("未能从西瓜视频页面中找到视频数据")?;
    let data = loose_json(raw)?;
    let video_info = &data["loaderData"]["video_(id)/page"]["videoInfoRes"];
    video_info["item_list"]
        .as_array()
        .and_then(|list| list.first())
        .cloned()
        .ok_or_else(|| {
            let reason = video_info["filter_list"]
                .as_array()
                .and_then(|list| list.first())
                .and_then(|item| item["detail_msg"].as_str())
                .unwrap_or("视频不存在或已下架");
            format!("西瓜视频解析失败：{reason}")
        })
}

pub(crate) async fn refresh(mid: &str, _prefer_direct: bool) -> Result<AudioSource, String> {
    let data = fetch_item(mid).await?;
    let info = from_item(mid, &data)?;
    Ok(info.source)
}
