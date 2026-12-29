//! 视频平台「只取音频」解析。
//!
//! 参考 `wujunwei928/parse-video-py` 的平台域名映射与各站分享页解析方式，
//! 用 Rust 原生 HTTP/JSON 实现，不依赖 Python 运行时。解析结果统一折算成
//! HotDownloader 的歌曲对象，因此可以直接复用现有的任务、队列与下载管线。
//!
//! 音频来源只有两类：
//! - [`AudioSource::Direct`]：平台直接给出独立音频流（如抖音 `music.play_url`），
//!   下载后即为音频文件，无需转码；
//! - [`AudioSource::Video`]：平台只提供带音轨的视频流，先下载视频，再由 ffmpeg
//!   抽取音频并删除临时视频，保证最终落盘的只有音频。
//!
//! 图集 / 纯图片内容一律忽略，不返回任何可下载项。

use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{json, Value};

use super::{Platform, CLIENT};

/// 只取 302 跳转头的客户端：短链解析不能跟随跳转，否则拿不到 Location。
static NO_REDIRECT_CLIENT: Lazy<reqwest::Client> = Lazy::new(|| {
    reqwest::Client::builder()
        .user_agent(mobile_ua())
        .timeout(std::time::Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("短链客户端初始化失败")
});

pub mod douyin;
pub mod extract;
pub mod headers;
pub mod kuaishou;
pub mod link;
pub mod redbook;
pub mod weibo;
pub mod xigua;

/// 解析出的视频音频信息。
#[derive(Debug, Clone)]
pub struct VideoAudioInfo {
    pub platform: Platform,
    /// 供下载时重新换取流链接使用的标识（分享链接或视频 ID）。
    pub mid: String,
    /// 清洗后的标题。
    pub title: String,
    /// 作者昵称（作为歌曲的 artist 展示）。
    pub artist: String,
    pub cover_url: String,
    pub source: AudioSource,
}

/// 音频流来源。
#[derive(Debug, Clone)]
pub enum AudioSource {
    /// 独立音频直链，扩展名为 `mp3` / `m4a` 等。
    Direct { url: String, ext: String },
    /// 含音轨的视频流，需要下载后抽取音频。
    Video { url: String },
}

impl AudioSource {
    /// 用于下载任务的品质文件名：扩展名决定最终落盘格式。
    pub fn quality_filename(&self) -> &'static str {
        match self {
            Self::Direct { ext, .. } if ext.eq_ignore_ascii_case("m4a") => "audio.m4a",
            Self::Direct { .. } => "audio.mp3",
            Self::Video { .. } => "video.mp4",
        }
    }

    /// 是否需要 ffmpeg 从视频中抽取音频。
    pub fn needs_extraction(&self) -> bool {
        matches!(self, Self::Video { .. })
    }

    /// 用于界面展示的品质标签；使用已有品质表中的 `192kaac`，
    /// 避免用户设置了固定音质时任务因找不到目标档位而被判失败。
    pub fn quality_label(&self) -> &'static str {
        "192kaac"
    }

    pub fn url(&self) -> &str {
        match self {
            Self::Direct { url, .. } | Self::Video { url } => url,
        }
    }
}

/// 按平台解析分享链接，只保留音频部分。
pub async fn parse(platform: Platform, url: &str) -> Result<VideoAudioInfo, String> {
    let info = match platform {
        Platform::Douyin => douyin::parse(url).await?,
        Platform::Kuaishou => kuaishou::parse(url).await?,
        Platform::Redbook => redbook::parse(url).await?,
        Platform::Weibo => weibo::parse(url).await?,
        Platform::Xigua => xigua::parse(url).await?,
        _ => return Err("该平台不支持视频音频解析".into()),
    };
    if info.source.url().is_empty() {
        return Err("该内容没有可提取的音频（可能是纯图文或已下架）".into());
    }
    Ok(info)
}

/// 判断已下载的文件是否只是含音轨的视频容器，需要 ffmpeg 抽取音频。
pub fn needs_audio_extraction(platform: Platform, quality_filename: &str) -> bool {
    platform.is_video_audio() && quality_filename.starts_with("video")
}

/// 折算成前端 `SongInfo` 结构，平台标识与单曲解析保持一致。
pub fn song_json(info: &VideoAudioInfo) -> Value {
    json!({
        "platform": info.platform.as_str(),
        "id": 0,
        "mid": info.mid,
        "title": if info.title.is_empty() { "视频音频".to_string() } else { info.title.clone() },
        "artist": info.artist,
        "album": "",
        "artists": if info.artist.is_empty() {
            json!([])
        } else {
            json!([{ "id": "", "mid": "", "name": info.artist, "coverUrl": "" }])
        },
        "albumId": "",
        "albumMid": "",
        "coverUrl": info.cover_url,
        "mediaMid": info.mid,
        "qualities": [{
            "quality": info.source.quality_label(),
            "filename": info.source.quality_filename(),
            "size": 0,
        }],
    })
}

/// 移动端 iOS UA：多数短视频分享页对桌面 UA 会返回登录墙；与设置页默认预设一致。
pub(crate) fn mobile_ua() -> &'static str {
    headers::DEFAULT_MOBILE_UA
}

/// 发送 GET 请求并返回文本；请求失败与 HTTP 错误统一转成中文提示。
pub(crate) async fn get_text(
    platform: Platform,
    url: &str,
    explicit: &[(&str, &str)],
) -> Result<String, String> {
    let mut request = CLIENT.get(url);
    for (name, value) in explicit {
        request = request.header(*name, *value);
    }
    let configured = headers::current_for(platform);
    let request = configured.apply_to_platform(request, platform, mobile_ua(), explicit);
    let response = request.send().await.map_err(|error| format!("网络错误: {}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("请求失败: HTTP {}", status.as_u16()));
    }
    response.text().await.map_err(|error| format!("读取响应失败: {error}"))
}

/// 发送不跟随跳转的 GET 请求，返回 (Location, Set-Cookie 列表)。
pub(crate) async fn get_redirect(
    platform: Platform,
    url: &str,
    explicit: &[(&str, &str)],
) -> Result<(Option<String>, Vec<String>), String> {
    let mut request = NO_REDIRECT_CLIENT.get(url);
    for (name, value) in explicit {
        request = request.header(*name, *value);
    }
    let configured = headers::current_for(platform);
    let request = configured.apply_to_platform(request, platform, mobile_ua(), explicit);
    let response = request.send().await.map_err(|error| format!("网络错误: {}", error.without_url()))?;
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let cookies = response
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or("").to_string())
        .filter(|value| !value.is_empty())
        .collect();
    Ok((location, cookies))
}

/// 以 `application/x-www-form-urlencoded` 发送 POST 并返回响应文本。
pub(crate) async fn post_text(
    platform: Platform,
    url: &str,
    explicit: &[(&str, &str)],
    body: &str,
) -> Result<String, String> {
    let mut request = CLIENT
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body.to_string());
    for (name, value) in explicit {
        request = request.header(*name, *value);
    }
    let configured = headers::current_for(platform);
    let request = configured.apply_to_platform(request, platform, mobile_ua(), explicit);
    let response = request.send().await.map_err(|error| format!("网络错误: {}", error.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("请求失败: HTTP {}", status.as_u16()));
    }
    response.text().await.map_err(|error| format!("读取响应失败: {error}"))
}

/// 在 HTML 中定位 `marker` 之后直到 `</script>` 的脚本内容。
pub(crate) fn script_after<'a>(html: &'a str, marker: &str) -> Option<&'a str> {
    let start = html.find(marker)? + marker.len();
    let rest = &html[start..];
    let end = rest.find("</script>").unwrap_or(rest.len());
    let value = rest[..end].trim();
    (!value.is_empty()).then_some(value)
}

/// 解析页面内嵌的「宽松 JSON」：容忍 `undefined`、尾逗号以及 Weibo 末尾的 `[0]`。
pub(crate) fn loose_json(raw: &str) -> Result<Value, String> {
    static UNDEFINED: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"\b(undefined|NaN|Infinity|-Infinity)\b").expect("正则编译失败"));
    static TRAILING_COMMA: Lazy<Regex> =
        Lazy::new(|| Regex::new(r",\s*([}\]])").expect("正则编译失败"));
    static UNQUOTED_KEY: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"([{,]\s*)([A-Za-z_$][A-Za-z0-9_$]*)\s*:"#).expect("正则编译失败")
    });

    let mut text = raw.trim().trim_end_matches(';').trim();
    if let Some(stripped) = text.strip_suffix("[0]") {
        text = stripped.trim();
    }
    let text = UNDEFINED.replace_all(text, "null");
    let text = TRAILING_COMMA.replace_all(&text, "$1");
    let text = UNQUOTED_KEY.replace_all(&text, r#"${1}"${2}":"#);
    serde_json::from_str(&text).map_err(|error| format!("解析页面内嵌数据失败: {error}"))
}

/// 判断 URL 是否指向独立音频文件（而不是 mp4 等视频容器）。
pub(crate) fn is_audio_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let parsed = reqwest::Url::parse(&lower).ok();
    let path = parsed.as_ref().map(|u| u.path()).unwrap_or("");
    if path.ends_with(".mp3")
        || path.ends_with(".m4a")
        || path.ends_with(".aac")
        || path.ends_with(".flac")
        || path.ends_with(".ogg")
        || path.ends_with(".opus")
        || path.ends_with(".wav")
        || path.contains("/ies-music/")
    {
        return true;
    }
    parsed.is_some_and(|u| {
        u.query_pairs().any(|(key, value)| {
            key.eq_ignore_ascii_case("mime_type") && value.to_ascii_lowercase().starts_with("audio/")
        })
    })
}

/// 从 URL 路径或 `mime_type` 查询参数推断音频扩展名。
pub(crate) fn audio_ext(url: &str) -> String {
    let lower = url.to_ascii_lowercase();
    if let Ok(parsed) = reqwest::Url::parse(&lower) {
        if let Some((_, mime)) = parsed.query_pairs().find(|(k, _)| k.eq_ignore_ascii_case("mime_type")) {
            if let Some(sub) = mime.rsplit('/').next() {
                let sub = sub.split(';').next().unwrap_or("");
                if matches!(sub, "mp3" | "mpeg" | "m4a" | "mp4a" | "aac" | "flac" | "ogg" | "opus" | "wav") {
                    return if sub == "mpeg" || sub == "mp4a" { "mp3".into() } else { sub.into() };
                }
            }
        }
        if let Some(ext) = std::path::Path::new(parsed.path()).extension().and_then(|e| e.to_str()) {
            if matches!(ext, "mp3" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "wav") {
                return ext.to_string();
            }
        }
    }
    "mp3".into()
}

/// 从一组候选 URL 中选出音频：优先独立音频流，否则返回第一个视频流。
pub(crate) fn pick_audio(candidates: &[String]) -> Option<AudioSource> {
    for url in candidates {
        if url.starts_with("http") && is_audio_url(url) {
            return Some(AudioSource::Direct {
                url: url.clone(),
                ext: audio_ext(url),
            });
        }
    }
    candidates
        .iter()
        .find(|url| url.starts_with("http"))
        .map(|url| AudioSource::Video { url: url.clone() })
}

/// 清洗 HTML 标签与多余空白，保留视频原始标题。
pub(crate) fn clean_text(raw: &str) -> String {
    static TAGS: Lazy<Regex> = Lazy::new(|| Regex::new(r"<[^>]+>").expect("正则编译失败"));
    static SPACES: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s+").expect("正则编译失败"));
    let plain = TAGS.replace_all(raw, " ");
    SPACES.replace_all(&plain, " ").trim().chars().take(120).collect()
}

/// 从 URL 中取查询参数（同时兼容 `#` fragment 内的路由参数）。
pub(crate) fn query_value(url: &str, key: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    let mut candidates = vec![parsed.clone()];
    if let (Some(host), Some(fragment)) = (parsed.host_str(), parsed.fragment()) {
        if let Ok(fragment_url) = reqwest::Url::parse(&format!("https://{host}/{fragment}")) {
            candidates.push(fragment_url);
        }
    }
    for candidate in candidates {
        if let Some((_, value)) = candidate.query_pairs().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
            return Some(value.into_owned());
        }
    }
    None
}

/// 取路径中最后一个非空段（去掉 `.html` 后缀）。
pub(crate) fn last_path_segment(url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(url).ok()?;
    parsed
        .path()
        .trim_end_matches('/')
        .rsplit('/')
        .find(|part| !part.is_empty())
        .map(|part| part.trim_end_matches(".html").to_string())
        .filter(|part| !part.is_empty())
}

/// 从宽泛的分享文案里取出第一个链接。
pub(crate) fn extract_url(text: &str) -> Option<&str> {
    static URL_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"https?://[^\s<>"'）】」》，。！？、]+"#).expect("正则编译失败")
    });
    URL_RE.find(text).map(|m| m.as_str())
}

/// 将 URL 列表（抖音 `url_list` 等）展开为 `Vec<String>`。
pub(crate) fn url_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// 取 JSON 中第一个非空字符串字段。
pub(crate) fn first_str<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    for key in keys {
        if let Some(text) = value[*key].as_str() {
            if !text.trim().is_empty() {
                return text;
            }
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_audio_urls_and_extensions() {
        assert_eq!(
            audio_ext("https://sf3-cdn-tos.douyinstatic.com/obj/ies-music/123.mp3"),
            "mp3"
        );
        assert_eq!(
            audio_ext("https://example.com/audio?mime_type=audio/mp4"),
            "mp3"
        );
        assert!(is_audio_url("https://example.com/obj/ies-music/123"));
        assert!(!is_audio_url("https://example.com/video.mp4?mime_type=video_mp4"));
    }

    #[test]
    fn picks_standalone_audio_before_video() {
        let candidates = vec![
            "https://example.com/video.mp4".into(),
            "https://example.com/music.mp3".into(),
        ];
        let picked = pick_audio(&candidates).unwrap();
        assert!(!picked.needs_extraction());
        assert_eq!(picked.url(), "https://example.com/music.mp3");
        assert_eq!(picked.quality_filename(), "audio.mp3");
    }

    #[test]
    fn loose_json_handles_undefined_and_weibo_suffix() {
        let value = loose_json(r#"{a: undefined, "b": [1,2,], "c": "ok"}[0]"#).unwrap();
        assert!(value["a"].is_null());
        assert_eq!(value["b"].as_array().unwrap().len(), 2);
        assert_eq!(value["c"], "ok");
    }

    #[test]
    fn cleans_html_tags_and_keeps_title() {
        assert_eq!(clean_text("<span>晴天</span>  <b>现场版</b>"), "晴天 现场版");
    }

    #[tokio::test]
    #[ignore = "live network smoke test"]
    async fn live_douyin_audio() {
        let info = parse(
            Platform::Douyin,
            "https://www.douyin.com/video/7424432820954598707",
        )
        .await
        .unwrap();
        println!("title={} artist={} mid={} source={:?}", info.title, info.artist, info.mid, info.source);
        assert!(!info.title.is_empty());
    }
}
