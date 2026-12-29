//! 抖音 / 抖音火山版分享链接解析（只取音频）。
//!
//! 与 `parse-video-py` 的 `DouYin` 保持一致：
//! - 短链 `v.douyin.com/xxx` 先跟随一次 302 取落地页；
//! - PC 链接从路径或 `modal_id` 取 aweme_id；
//! - 优先请求 `slidesinfo` 接口，失败回退 `window._ROUTER_DATA` 页面 SSR。
//!
//! 音频取自 `music.play_url.url_list`（独立 mp3）；若只有 `video.play_addr`，
//! 则标记为视频源，下载后由 ffmpeg 抽取音轨。

use serde_json::Value;

use super::{
    clean_text, extract_url, first_str, get_redirect, get_text, is_audio_url, last_path_segment,
    loose_json, mobile_ua, pick_audio, query_value, script_after, url_list, AudioSource,
    VideoAudioInfo,
};
use crate::platforms::Platform;

const SLIDES_API: &str = "https://www.iesdouyin.com/web/api/v2/aweme/slidesinfo/?aweme_ids=%5B{id}%5D";
const SHARE_PAGE: &str = "https://www.iesdouyin.com/share/video/{id}/";

pub async fn parse(input: &str) -> Result<VideoAudioInfo, String> {
    let share_url = extract_url(input).unwrap_or(input).trim();
    let parsed = reqwest::Url::parse(share_url).map_err(|_| "无效的抖音链接".to_string())?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let bare = host.strip_prefix("www.").unwrap_or(&host);

    let video_id = if bare == "v.douyin.com" {
        let (location, _) = get_redirect(
            Platform::Douyin,
            share_url,
            &[("User-Agent", mobile_ua())],
        )
        .await?;
        let location = location.ok_or("抖音短链未返回跳转地址")?;
        // 抖音短链可能跳转到西瓜视频，直接交给西瓜解析器。
        if location.to_ascii_lowercase().contains("ixigua.com") {
            return super::xigua::parse(&location).await;
        }
        video_id_from_url(&location).ok_or("未能从抖音短链中提取视频 ID")?
    } else if matches!(bare, "douyin.com" | "iesdouyin.com" | "m.douyin.com") {
        video_id_from_url(share_url).ok_or("未能从抖音链接中提取视频 ID")?
    } else {
        return Err("不是支持的抖音链接".into());
    };

    let data = match fetch_slides(&video_id).await {
        Some(value) => value,
        None => fetch_router_data(&video_id).await?,
    };

    let desc = clean_text(first_str(&data, &["desc", "title"]));
    let author = &data["author"];
    let artist = clean_text(first_str(author, &["nickname"]));
    let artist = if artist.is_empty() {
        clean_text(first_str(&data["music"], &["author", "owner_nickname"]))
    } else {
        artist
    };
    let cover = no_webp_url(&url_list(&data["video"]["cover"]["url_list"]));
    let is_gallery = data["images"].as_array().is_some_and(|items| !items.is_empty());

    let mut candidates = Vec::new();
    // 独立背景音乐直链优先：这是真正的纯音频文件（mp3/m4a）。
    candidates.extend(url_list(&data["music"]["play_url"]["url_list"]));
    if let Some(uri) = data["video"]["play_addr"]["uri"].as_str() {
        if is_audio_url(uri) {
            candidates.push(uri.to_string());
        }
    }
    let play_urls: Vec<String> = url_list(&data["video"]["play_addr"]["url_list"])
        .into_iter()
        .map(|url| url.replace("playwm", "play"))
        .collect();
    if is_gallery {
        // 图集没有视频，play_addr 若非独立音频则必须忽略，避免下载无效 mp4。
        candidates.extend(play_urls.into_iter().filter(|url| is_audio_url(url)));
    } else {
        candidates.extend(play_urls);
    }

    let source = pick_audio(&candidates)
        .ok_or("该抖音内容是纯图文，没有可提取的音频")?;
    let mid = first_str(&data, &["aweme_id"]);
    let mid = if mid.is_empty() { video_id } else { mid.to_string() };

    Ok(VideoAudioInfo {
        platform: Platform::Douyin,
        mid,
        title: desc,
        artist,
        cover_url: cover,
        source,
    })
}

/// 下载时按 aweme_id 重新换取音频直链，避免分享链接过期或被平台风控。
pub(crate) async fn refresh(mid: &str, prefer_direct: bool) -> Result<AudioSource, String> {
    let data = fetch_slides(mid)
        .await
        .ok_or("抖音音频链接已过期且无法重新解析，请重新粘贴分享链接")?;
    let is_gallery = data["images"].as_array().is_some_and(|items| !items.is_empty());
    let mut candidates = url_list(&data["music"]["play_url"]["url_list"]);
    let play_urls: Vec<String> = url_list(&data["video"]["play_addr"]["url_list"])
        .into_iter()
        .map(|url| url.replace("playwm", "play"))
        .collect();
    if is_gallery {
        candidates.extend(play_urls.into_iter().filter(|url| is_audio_url(url)));
    } else if !prefer_direct {
        candidates.extend(play_urls);
    }
    pick_audio(&candidates).ok_or_else(|| "抖音未返回可下载的音频流".to_string())
}

fn video_id_from_url(url: &str) -> Option<String> {
    if let Some(modal_id) = query_value(url, "modal_id") {
        return Some(modal_id);
    }
    if let Some(id) = query_value(url, "aweme_id") {
        return Some(id);
    }
    let segment = last_path_segment(url)?;
    // 排除 /video、/note、/share 等路径词。
    if segment.chars().all(|c| c.is_ascii_digit()) && segment.len() >= 8 {
        Some(segment)
    } else {
        None
    }
}

async fn fetch_slides(video_id: &str) -> Option<Value> {
    let base = SLIDES_API.replace("{id}", video_id);
    for url in [base.clone(), format!("{base}&request_source=200")] {
        if let Ok(text) = get_text(Platform::Douyin, &url, &[("User-Agent", mobile_ua())]).await {
            if let Ok(data) = serde_json::from_str::<Value>(&text) {
                if let Some(item) = data["aweme_details"].as_array().and_then(|list| list.first()) {
                    return Some(item.clone());
                }
            }
        }
    }
    None
}

async fn fetch_router_data(video_id: &str) -> Result<Value, String> {
    let url = SHARE_PAGE.replace("{id}", video_id);
    let html = get_text(Platform::Douyin, &url, &[("User-Agent", mobile_ua())]).await?;
    let raw = script_after(&html, "window._ROUTER_DATA")
        .ok_or("未能从抖音页面中找到视频数据")?;
    let data = loose_json(raw)?;
    let loader = &data["loaderData"];
    let video_info = loader["video_(id)/page"]["videoInfoRes"]
        .as_object()
        .or_else(|| loader["note_(id)/page"]["videoInfoRes"].as_object())
        .ok_or("抖音页面数据结构无法识别")?;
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
            format!("抖音解析失败：{reason}")
        })
}

fn no_webp_url(urls: &[String]) -> String {
    urls.iter()
        .find(|url| !url.to_ascii_lowercase().ends_with(".webp"))
        .or_else(|| urls.first())
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_aweme_id_from_pc_and_share_urls() {
        assert_eq!(
            video_id_from_url("https://www.douyin.com/video/7424432820954598707"),
            Some("7424432820954598707".into())
        );
        assert_eq!(
            video_id_from_url("https://www.douyin.com/jingxuan?modal_id=7424432820954598707"),
            Some("7424432820954598707".into())
        );
        assert_eq!(
            video_id_from_url("https://www.iesdouyin.com/share/video/7424432820954598707/?region=CN"),
            Some("7424432820954598707".into())
        );
        assert_eq!(video_id_from_url("https://www.douyin.com/user/foo"), None);
    }

    #[test]
    fn audio_ext_uses_url_extension() {
        assert_eq!(
            crate::platforms::video_audio::audio_ext("https://example.com/a.m4a?x=1"),
            "m4a"
        );
    }
}
