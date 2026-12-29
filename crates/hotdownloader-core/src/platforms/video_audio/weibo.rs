//! 微博视频解析（只取音频）。
//!
//! 参考 `parse-video-py` 的 `WeiBo`：
//! - `/tv/show/<id>`、`show?fid=<id>` 走 `h5.video.weibo.com/api/component`；
//! - 普通微博帖子先试 `m.weibo.cn/statuses/show`，只处理带视频的帖子。

use serde_json::Value;

use super::{
    clean_text, extract_url, first_str, get_text, mobile_ua, pick_audio, post_text, query_value,
    AudioSource, VideoAudioInfo,
};
use crate::platforms::Platform;

pub async fn parse(input: &str) -> Result<VideoAudioInfo, String> {
    let share_url = extract_url(input).unwrap_or(input).trim();
    let parsed = reqwest::Url::parse(share_url).map_err(|_| "无效的微博链接".to_string())?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host);
    if !(matches!(bare, "weibo.com" | "weibo.cn" | "m.weibo.cn")
        || host.ends_with(".weibo.com")
        || host.ends_with(".weibo.cn"))
    {
        return Err("不是支持的微博链接".into());
    }

    let video_id = query_value(share_url, "fid").or_else(|| {
        let path = parsed.path();
        if path.starts_with("/tv/show/") || path.starts_with("/show/") {
            path.trim_start_matches("/tv/show/")
                .trim_start_matches("/show/")
                .split('/')
                .next()
                .map(str::to_owned)
                .filter(|s| !s.is_empty())
        } else {
            None
        }
    });

    if let Some(video_id) = video_id {
        parse_video_component(&video_id).await
    } else {
        let post_id = parsed
            .path()
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .ok_or("未能从微博链接中提取帖子 ID")?;
        parse_post(post_id).await
    }
}

async fn parse_video_component(video_id: &str) -> Result<VideoAudioInfo, String> {
    let req_url = format!("https://h5.video.weibo.com/api/component?page=/show/{video_id}");
    let referer = format!("https://h5.video.weibo.com/show/{video_id}");
    let body = format!(
        "data={{\"Component_Play_Playinfo\":{{\"oid\":\"{video_id}\"}}}}"
    );
    let raw = post_text(
        Platform::Weibo,
        &req_url,
        &[
            ("Referer", referer.as_str()),
            ("User-Agent", mobile_ua()),
        ],
        &body,
    )
    .await?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| format!("微博响应解析失败: {e}"))?;
    let data = &value["data"]["Component_Play_Playinfo"];
    if !data.is_object() {
        return Err("微博视频已失效或未返回播放信息".into());
    }

    let mut candidates = Vec::new();
    if let Some(urls) = data["urls"].as_object() {
        // urls 的键是码率，取码率最高（最后）的一条；数值可能不是按序排列，按数值排序。
        if let Some((_, url)) = urls.iter().max_by_key(|(k, _)| k.parse::<u64>().unwrap_or(0)) {
            if let Some(url) = url.as_str() {
                candidates.push(prefix_https(url));
            }
        }
    }
    if let Some(url) = data["stream_url"].as_str() {
        candidates.push(prefix_https(url));
    }
    let source = pick_audio(&candidates).ok_or("微博未返回可下载的音频")?;

    Ok(VideoAudioInfo {
        platform: Platform::Weibo,
        mid: video_id.to_string(),
        title: clean_text(first_str(data, &["title", "page_title"])),
        artist: clean_text(first_str(data, &["author"])),
        cover_url: prefix_https(first_str(data, &["cover_image"])),
        source,
    })
}

async fn parse_post(post_id: &str) -> Result<VideoAudioInfo, String> {
    let url = format!("https://m.weibo.cn/statuses/show?id={post_id}");
    let raw = get_text(
        Platform::Weibo,
        &url,
        &[
            ("Referer", "https://m.weibo.cn/"),
            ("X-Requested-With", "XMLHttpRequest"),
            ("User-Agent", mobile_ua()),
        ],
    )
    .await?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| format!("微博响应解析失败: {e}"))?;
    let data = &value["data"];
    let media = &data["page_info"]["media_info"];
    let mut candidates = Vec::new();
    for key in ["mp4", "mp4_720p_mp4", "mp4_hd_url", "stream_url", "playback_list_url"] {
        if let Some(url) = media[key].as_str() {
            candidates.push(prefix_https(url));
        }
    }
    let source = pick_audio(&candidates).ok_or("该微博不是视频，没有可提取的音频")?;
    let title = clean_text(first_str(&data["page_info"], &["page_title", "title"]));
    let title = if title.is_empty() {
        clean_text(first_str(&data, &["status_title", "text"]))
    } else {
        title
    };
    Ok(VideoAudioInfo {
        platform: Platform::Weibo,
        mid: post_id.to_string(),
        title,
        artist: clean_text(first_str(&data["user"], &["screen_name"])),
        cover_url: prefix_https(first_str(&data["page_info"], &["page_pic"])),
        source,
    })
}

pub(crate) async fn refresh(mid: &str, _prefer_direct: bool) -> Result<AudioSource, String> {
    if query_value(mid, "fid").is_some() || mid.chars().all(|c| c.is_ascii_alphanumeric()) {
        if let Ok(info) = parse_video_component(mid).await {
            return Ok(info.source);
        }
    }
    let info = parse_post(mid).await?;
    Ok(info.source)
}

fn prefix_https(raw: &str) -> String {
    if raw.starts_with("//") {
        format!("https:{raw}")
    } else {
        raw.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_protocol_relative_media_urls() {
        assert_eq!(prefix_https("//weibo.com/a.mp4"), "https://weibo.com/a.mp4");
        assert_eq!(prefix_https("https://weibo.com/a.mp4"), "https://weibo.com/a.mp4");
    }
}
