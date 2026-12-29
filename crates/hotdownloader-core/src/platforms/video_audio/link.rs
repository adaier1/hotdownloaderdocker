//! 视频音频任务的下载链接刷新入口。
//!
//! 任务只持久化平台标识、`song_mid` 与品质文件名（`audio.mp3` / `audio.m4a` / `video.mp4`），
//! 真正下载时按这两项重新解析出最新流地址，避免分享页签名提前过期。

use super::{douyin, kuaishou, redbook, weibo, xigua, AudioSource};
use crate::platforms::Platform;

pub async fn get_download_link(
    platform: Platform,
    song_mid: &str,
    filename: &str,
) -> Result<(String, String), String> {
    let prefer_direct = !filename.starts_with("video");
    let source = match platform {
        Platform::Douyin => douyin::refresh(song_mid, prefer_direct).await?,
        Platform::Kuaishou => kuaishou::refresh(song_mid, prefer_direct).await?,
        Platform::Redbook => redbook::refresh(song_mid, prefer_direct).await?,
        Platform::Weibo => weibo::refresh(song_mid, prefer_direct).await?,
        Platform::Xigua => xigua::refresh(song_mid, prefer_direct).await?,
        _ => return Err("该平台不支持视频音频链接刷新".into()),
    };
    match (&source, prefer_direct) {
        (AudioSource::Direct { .. }, true) | (AudioSource::Video { .. }, false) => {
            Ok((source.url().to_string(), String::new()))
        }
        _ => Err("该视频的音频来源已变化，请重新解析分享链接后下载".into()),
    }
}
