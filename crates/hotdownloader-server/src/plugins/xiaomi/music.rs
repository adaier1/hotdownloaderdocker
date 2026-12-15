//! 小米音响的曲目来源：飞牛音乐（trim.music）。
//!
//! 不再读本地下载目录，点歌时从飞牛音乐拉取账号下的全部曲目，在内存里按
//! 精确 / 歌手 / 包含 / 编辑距离匹配；播放时把飞牛音频流经本服务代理给音箱。
//! 曲目列表做短 TTL 缓存，飞牛扫描完成后由运行时主动失效。

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::plugins::fnmusic::{self, FnMusicClient, FnMusicConfig, FnPlaylist, FnTrack};
use super::library::{normalize, within_distance};
use super::XiaomiStore;

/// 曲目列表缓存时长：点歌前不必每次都向 NAS 拉全量列表。
const TRACK_TTL: Duration = Duration::from_secs(30);
/// 飞牛音乐登录令牌缓存时长；取流或拉列表返回 token 过期时会强制重登。
const TOKEN_TTL: Duration = Duration::from_secs(1800);

pub(super) struct TrackCache {
    pub key: String,
    pub at: Instant,
    pub tracks: Arc<Vec<FnTrack>>,
}

pub(super) struct PlaylistCache {
    pub key: String,
    pub at: Instant,
    pub playlists: Arc<Vec<FnPlaylist>>,
}

pub(super) struct FnToken {
    pub key: String,
    pub token: String,
    pub at: Instant,
}

impl XiaomiStore {
    fn fn_key(config: &FnMusicConfig) -> String {
        format!(
            "{}|{}|{}",
            config.base_url.trim(),
            config.username.trim(),
            config.password
        )
    }

    fn missing_login_error() -> String {
        "还没有登录飞牛音乐账号，请先在「小米音响 → 曲库」里登录".to_string()
    }

    /// 取得飞牛 API 基址与 music-token；`force` 为真时忽略缓存重新登录。
    async fn fn_login(
        &self,
        config: &FnMusicConfig,
        force: bool,
    ) -> Result<(String, String), String> {
        let base = fnmusic::api_base(&config.base_url)?;
        if config.username.trim().is_empty() || config.password.is_empty() {
            return Err(Self::missing_login_error());
        }
        let key = Self::fn_key(config);
        if !force {
            let guard = self.fn_tokens.lock().await;
            if let Some(cached) = guard.as_ref() {
                if cached.key == key && cached.at.elapsed() < TOKEN_TTL {
                    return Ok((base, cached.token.clone()));
                }
            }
        }
        let client = FnMusicClient::new()?;
        let token = client
            .login(&base, config.username.trim(), &config.password)
            .await?;
        *self.fn_tokens.lock().await = Some(FnToken {
            key,
            token: token.clone(),
            at: Instant::now(),
        });
        Ok((base, token))
    }

    /// 拉取飞牛音乐曲目列表；短时缓存，令牌过期自动重登一次。
    async fn fn_tracks(&self) -> Result<Arc<Vec<FnTrack>>, String> {
        let config = self.fnmusic.config();
        if config.base_url.trim().is_empty()
            || config.username.trim().is_empty()
            || config.password.is_empty()
        {
            return Err(Self::missing_login_error());
        }
        let key = Self::fn_key(&config);
        if let Ok(guard) = self.track_cache.lock() {
            if let Some(cache) = guard.as_ref() {
                if cache.key == key && cache.at.elapsed() < TRACK_TTL {
                    return Ok(cache.tracks.clone());
                }
            }
        }
        let client = FnMusicClient::new()?;
        let (base, token) = self.fn_login(&config, false).await?;
        let tracks = match client.list_tracks(&base, &token).await {
            Ok(tracks) => tracks,
            Err(error) if error.contains("token 已过期") => {
                let (base, token) = self.fn_login(&config, true).await?;
                client.list_tracks(&base, &token).await?
            }
            Err(error) => return Err(error),
        };
        let tracks = Arc::new(tracks);
        if let Ok(mut guard) = self.track_cache.lock() {
            *guard = Some(TrackCache {
                key,
                at: Instant::now(),
                tracks: tracks.clone(),
            });
        }
        // 飞牛曲库刷新时顺手结清缺歌：新补进 NAS 的歌能自动标 filled。
        let settled = self
            .with_misses(|db| db.settle_misses_by(|needle| select_track(&tracks, needle).is_some()))
            .unwrap_or(0);
        if settled > 0 {
            log::info!("[插件] 飞牛曲库补齐缺歌 {settled} 条");
        }
        Ok(tracks)
    }

    /// 拉取飞牛音乐歌单列表；短时缓存，令牌过期自动重登一次。
    async fn fn_playlists(&self) -> Result<Arc<Vec<FnPlaylist>>, String> {
        let config = self.fnmusic.config();
        if config.base_url.trim().is_empty()
            || config.username.trim().is_empty()
            || config.password.is_empty()
        {
            return Err(Self::missing_login_error());
        }
        let key = Self::fn_key(&config);
        if let Ok(guard) = self.playlist_cache.lock() {
            if let Some(cache) = guard.as_ref() {
                if cache.key == key && cache.at.elapsed() < TRACK_TTL {
                    return Ok(cache.playlists.clone());
                }
            }
        }
        let client = FnMusicClient::new()?;
        let (base, token) = self.fn_login(&config, false).await?;
        let playlists = match client.list_playlists(&base, &token).await {
            Ok(playlists) => playlists,
            Err(error) if error.contains("token 已过期") => {
                let (base, token) = self.fn_login(&config, true).await?;
                client.list_playlists(&base, &token).await?
            }
            Err(error) => return Err(error),
        };
        let playlists = Arc::new(playlists);
        if let Ok(mut guard) = self.playlist_cache.lock() {
            *guard = Some(PlaylistCache {
                key,
                at: Instant::now(),
                playlists: playlists.clone(),
            });
        }
        Ok(playlists)
    }

    /// 曲库页用：返回飞牛音乐账号下的全部歌单。
    pub async fn fn_playlists_view(&self) -> Result<Vec<FnPlaylist>, String> {
        self.fn_playlists().await.map(|items| (*items).clone())
    }

    /// 按语音口令关键词找歌单；空关键词随机取一个（优先取有曲目的）。
    pub(super) async fn resolve_fn_playlist(
        &self,
        keyword: &str,
    ) -> Result<Option<FnPlaylist>, String> {
        let playlists = self.fn_playlists().await?;
        Ok(select_playlist(&playlists, keyword))
    }

    /// 拉取某个歌单的有序曲目；令牌过期自动重登一次。
    pub async fn fn_playlist_tracks(&self, playlist_guid: &str) -> Result<Vec<FnTrack>, String> {
        let config = self.fnmusic.config();
        let client = FnMusicClient::new()?;
        let (base, token) = self.fn_login(&config, false).await?;
        match client.playlist_tracks(&base, &token, playlist_guid).await {
            Ok(tracks) => Ok(tracks),
            Err(error) if error.contains("token 已过期") => {
                let (base, token) = self.fn_login(&config, true).await?;
                client.playlist_tracks(&base, &token, playlist_guid).await
            }
            Err(error) => Err(error),
        }
    }

    /// 按语音口令关键词在飞牛曲库里找一首歌；空关键词表示随机取第一首。
    /// `Err` 表示飞牛账号未配置或 NAS 不可用，`Ok(None)` 表示曲库里没有匹配。
    pub(super) async fn resolve_fn_song(&self, keyword: &str) -> Result<Option<FnTrack>, String> {
        let tracks = self.fn_tracks().await?;
        Ok(select_track(&tracks, keyword).map(|(track, reason)| {
            log::info!("[插件] 飞牛曲库命中（{reason}）：{}", track.display_name());
            track
        }))
    }

    /// 单曲队列切歌：按飞牛曲库顺序取当前曲目相邻的一首（首尾循环）。
    pub(super) async fn adjacent_fn_track(
        &self,
        current_guid: &str,
        delta: isize,
    ) -> Result<Option<FnTrack>, String> {
        let tracks = self.fn_tracks().await?;
        if tracks.is_empty() {
            return Ok(None);
        }
        let len = tracks.len() as isize;
        let target = match tracks.iter().position(|track| track.guid == current_guid) {
            Some(position) => (position as isize + delta).rem_euclid(len) as usize,
            None => 0,
        };
        Ok(Some(tracks[target].clone()))
    }

    /// 代理取流：带登录 Cookie 请求飞牛音频流，透传 Range，响应体交给 HTTP 层流式转发。
    pub async fn open_fn_stream(
        &self,
        guid: &str,
        range: Option<&str>,
    ) -> Result<reqwest::Response, String> {
        if guid.trim().is_empty() {
            return Err("缺少曲目 ID".to_string());
        }
        let config = self.fnmusic.config();
        let client = FnMusicClient::new()?;
        let (base, token) = self.fn_login(&config, false).await?;
        match client.stream_track(&base, &token, guid, range).await {
            Ok(response) => Ok(response),
            Err(error) if error.contains("token 已过期") => {
                let (base, token) = self.fn_login(&config, true).await?;
                client.stream_track(&base, &token, guid, range).await
            }
            Err(error) => Err(error),
        }
    }

    /// 飞牛曲库 / 歌单变化（扫描 / 修改账号）后清掉缓存，下次点歌重新拉取。
    pub fn invalidate_music_cache(&self) {
        if let Ok(mut guard) = self.track_cache.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.playlist_cache.lock() {
            *guard = None;
        }
    }

    /// 曲库页展示：按关键词筛出飞牛曲目，返回（匹配总数，当前页列表）。
    pub async fn fn_tracks_view(
        &self,
        keyword: &str,
        limit: usize,
    ) -> Result<(usize, Vec<FnTrack>), String> {
        let tracks = self.fn_tracks().await?;
        let needle = normalize(keyword);
        let mut selected: Vec<FnTrack> = tracks
            .iter()
            .filter(|track| {
                needle.is_empty()
                    || normalize(&format!(
                        "{} {} {}",
                        track.title,
                        track.artist_text(),
                        track.album
                    ))
                    .contains(&needle)
            })
            .cloned()
            .collect();
        let total = selected.len();
        selected.truncate(limit.clamp(1, 500));
        Ok((total, selected))
    }
}

/// 按关键词在飞牛歌单里挑一个：空关键词取第一个有曲目的歌单；否则精确 →
/// 歌单名包含关键词 → 编辑距离 ≤1。
pub(super) fn select_playlist(playlists: &[FnPlaylist], keyword: &str) -> Option<FnPlaylist> {
    if playlists.is_empty() {
        return None;
    }
    let needle = normalize(keyword);
    if needle.is_empty() {
        return playlists
            .iter()
            .find(|item| item.track_count > 0)
            .or_else(|| playlists.first())
            .cloned();
    }
    if let Some(found) = playlists
        .iter()
        .find(|item| normalize(&item.name) == needle)
    {
        return Some(found.clone());
    }
    if let Some(found) = playlists
        .iter()
        .find(|item| normalize(&item.name).contains(&needle))
    {
        return Some(found.clone());
    }
    if needle.chars().count() >= 2 {
        if let Some(found) = playlists
            .iter()
            .find(|item| within_distance(&normalize(&item.name), &needle, 1))
        {
            return Some(found.clone());
        }
    }
    None
}

/// 按关键词在飞牛曲目里挑一首：
/// 精确（歌名 / 歌手-歌名）→ 歌手 → 包含 → 编辑距离 ≤1。
pub(super) fn select_track(
    tracks: &[FnTrack],
    keyword: &str,
) -> Option<(FnTrack, &'static str)> {
    let first = tracks.first()?;
    let needle = normalize(keyword);
    if needle.is_empty() {
        return Some((first.clone(), "随机"));
    }

    // 1. 歌名完全相等，或「歌名 + 歌手」归一化后相等。
    for track in tracks {
        let title = normalize(&track.title);
        let combined = normalize(&format!("{} {}", track.title, track.artist_text()));
        if title == needle || combined == needle {
            return Some((track.clone(), "精确"));
        }
    }
    // 2. 歌手完全相等（「周杰伦的歌」）。
    for track in tracks {
        let artist = normalize(&track.artist_text());
        if !artist.is_empty()
            && (artist == needle
                || track
                    .artists
                    .iter()
                    .any(|name| normalize(name) == needle))
        {
            return Some((track.clone(), "歌手"));
        }
    }
    // 3. 歌名 / 歌手 / 专辑包含关键词。
    for track in tracks {
        let haystack = normalize(&format!(
            "{} {} {}",
            track.title,
            track.artist_text(),
            track.album
        ));
        if !needle.is_empty() && haystack.contains(&needle) {
            return Some((track.clone(), "包含"));
        }
    }
    // 4. 容忍听错一两个字（「偏偏」→「偏爱」）。
    if needle.chars().count() >= 2 {
        for track in tracks {
            let title = normalize(&track.title);
            let combined = normalize(&format!("{} {}", track.title, track.artist_text()));
            if within_distance(&title, &needle, 1) || within_distance(&combined, &needle, 1) {
                return Some((track.clone(), "近似"));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(title: &str, artists: &[&str], album: &str) -> FnTrack {
        FnTrack {
            guid: format!("guid-{title}"),
            title: title.to_string(),
            artists: artists.iter().map(|name| name.to_string()).collect(),
            album: album.to_string(),
            duration_ms: 200_000,
            format: "flac".into(),
        }
    }

    fn tracks() -> Vec<FnTrack> {
        vec![
            track("海阔天空", &["Beyond"], "乐与怒"),
            track("偏爱", &["张芸京"], "仙剑奇侠传三"),
            track("晴天", &["周杰伦"], "叶惠美"),
            track("晴天 (Live)", &["周杰伦"], "演唱会"),
            track("成都", &["赵雷"], "无法长大"),
        ]
    }

    #[test]
    fn selects_by_title_artist_contains_and_fuzzy() {
        let all = tracks();
        assert_eq!(select_track(&all, "海阔天空").unwrap().0.title, "海阔天空");
        assert_eq!(select_track(&all, "海阔天空").unwrap().1, "精确");

        // 仅歌手命中
        let (artist_song, reason) = select_track(&all, "周杰伦").unwrap();
        assert_eq!(artist_song.title, "晴天");
        assert_eq!(reason, "歌手");

        // 包含专辑 / 部分歌名
        assert_eq!(select_track(&all, "无法长大").unwrap().0.title, "成都");

        // 听错一个字
        let (fuzzy, reason) = select_track(&all, "偏偏").unwrap();
        assert_eq!(fuzzy.title, "偏爱");
        assert_eq!(reason, "近似");

        // 空关键词随机取第一首
        assert_eq!(select_track(&all, "").unwrap().1, "随机");
        assert!(select_track(&all, "不存在的歌").is_none());
        assert!(select_track(&[], "海阔天空").is_none());
    }

    #[test]
    fn strips_version_suffix_when_matching() {
        let all = tracks();
        assert_eq!(select_track(&all, "晴天 (Live)").unwrap().1, "精确");
    }

    #[test]
    fn selects_playlist_by_name_contains_or_fuzzy() {
        let playlists = vec![
            FnPlaylist {
                guid: "p1".into(),
                name: "随便来点".into(),
                track_count: 14,
            },
            FnPlaylist {
                guid: "p2".into(),
                name: "来点雅的音乐".into(),
                track_count: 0,
            },
            FnPlaylist {
                guid: "p3".into(),
                name: "来点DJ".into(),
                track_count: 11,
            },
            FnPlaylist {
                guid: "p4".into(),
                name: "来点古风".into(),
                track_count: 26,
            },
        ];
        assert_eq!(select_playlist(&playlists, "来点古风").unwrap().guid, "p4");
        assert_eq!(select_playlist(&playlists, "古风").unwrap().guid, "p4");
        assert_eq!(select_playlist(&playlists, "dj").unwrap().guid, "p3");
        // 空关键词优先取第一个有曲目的歌单
        assert_eq!(select_playlist(&playlists, "").unwrap().guid, "p1");
        // 听错 / 少一个字
        assert_eq!(select_playlist(&playlists, "随便来").unwrap().guid, "p1");
        assert!(select_playlist(&playlists, "根本没有").is_none());
        assert!(select_playlist(&[], "随便来点").is_none());
    }
}
