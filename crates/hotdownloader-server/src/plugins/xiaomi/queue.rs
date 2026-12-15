//! 播放队列：歌单点播、自动下一首、上一首 / 下一首 / 停止。
//!
//! 音箱只认「当前这一条流」，没有真正的队列概念；这里在服务端维护歌单队列：
//! 每切一首就推送一次，并起一个轻量监控任务回读播放状态，发现这一首播完（接近
//! 时长、进度回绕或播放器停了）就自动推下一首，最后一首播完自动停止。

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::plugins::fnmusic::FnTrack;
use super::play::{AutoPlay, PlayReport};
use super::XiaomiStore;

/// 回读播放状态的间隔：太长切歌慢，太短浪费小米接口。
const MONITOR_INTERVAL: Duration = Duration::from_millis(1500);
/// 监控任务最长存活时间，防止异常情况下无限挂着。
const MONITOR_MAX: Duration = Duration::from_secs(2 * 3600);

#[derive(Clone)]
pub(super) struct DeviceQueue {
    pub playlist_guid: String,
    pub playlist_name: String,
    pub tracks: Vec<FnTrack>,
    pub index: usize,
    /// 每次开始播放一首歌都自增；旧监控任务发现代号变了就退出。
    pub play_token: u64,
    pub started_at: u64,
}

/// 队列切歌目标：歌单内下标，或单曲队列按曲库顺序换相邻曲目。
enum StepTarget {
    Index(usize),
    Catalog { current: String, delta: isize },
}

impl XiaomiStore {
    fn next_play_token(&self) -> u64 {
        self.play_seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// 清空某台音箱的播放队列（不主动停音箱，调用方决定要不要 player_op stop）。
    pub fn clear_queue(&self, device_id: &str) {
        if let Ok(mut queues) = self.queues.lock() {
            if let Some(queue) = queues.remove(device_id) {
                log::info!("[插件] 已清空播放队列：{}", queue.playlist_name);
            }
        }
    }

    /// 当前队列状态（优先第一台接管中的音箱）；没有队列时返回 null。
    pub fn queue_view_json(&self) -> Value {
        let default_device = self.first_takeover_device();
        let Ok(queues) = self.queues.lock() else {
            return Value::Null;
        };
        let picked = default_device
            .as_deref()
            .and_then(|device| queues.get(device).map(|queue| (device, queue)))
            .or_else(|| queues.iter().next().map(|(device, queue)| (device.as_str(), queue)));
        let Some((device_id, queue)) = picked else {
            return Value::Null;
        };
        let tracks: Vec<Value> = queue
            .tracks
            .iter()
            .map(|track| {
                json!({
                    "guid": track.guid,
                    "title": track.title,
                    "artist": track.artist_text(),
                    "album": track.album,
                    "durationMs": track.duration_ms,
                    "format": track.format,
                })
            })
            .collect();
        json!({
            "active": true,
            "playlistGuid": queue.playlist_guid,
            "playlistName": queue.playlist_name,
            "deviceId": device_id,
            "index": queue.index,
            "total": queue.tracks.len(),
            "tracks": tracks,
        })
    }

    fn queue_play_token(&self, device_id: &str) -> Option<u64> {
        self.queues
            .lock()
            .ok()
            .and_then(|queues| queues.get(device_id).map(|queue| queue.play_token))
    }

    /// 用歌单 guid 开始点播：拉取歌单曲目，建立队列并播放第一首。
    pub async fn play_playlist_guid(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        playlist_guid: &str,
    ) -> Result<PlayReport, String> {
        let tracks = self.fn_playlist_tracks(playlist_guid).await?;
        if tracks.is_empty() {
            return Err("歌单里还没有曲目".to_string());
        }
        let playlists = self.fn_playlists_view().await.unwrap_or_default();
        let name = playlists
            .iter()
            .find(|item| item.guid == playlist_guid)
            .map(|item| item.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "歌单".to_string());
        {
            let mut queues = self
                .queues
                .lock()
                .map_err(|_| "播放队列被占用".to_string())?;
            queues.insert(
                device_id.to_string(),
                DeviceQueue {
                    playlist_guid: playlist_guid.to_string(),
                    playlist_name: name,
                    tracks,
                    index: 0,
                    play_token: 0,
                    started_at: now_millis(),
                },
            );
        }
        self.play_queue_at(device_id, hardware, 0).await
    }

    /// 单曲点播也走同一个队列：队列里只有这一首，同样受播放监控管理。
    /// 播完后监控任务清空队列并停止播放；上一首 / 下一首按飞牛曲库顺序切歌。
    pub(super) async fn play_single_track(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        track: FnTrack,
    ) -> Result<PlayReport, String> {
        if self.stream_base().is_none() {
            return Err("还没有记录音箱可访问的服务地址，请从局域网地址打开页面后再点播".to_string());
        }
        {
            let mut queues = self
                .queues
                .lock()
                .map_err(|_| "播放队列被占用".to_string())?;
            queues.insert(
                device_id.to_string(),
                DeviceQueue {
                    playlist_guid: String::new(),
                    playlist_name: "单曲点播".to_string(),
                    tracks: vec![track],
                    index: 0,
                    play_token: 0,
                    started_at: now_millis(),
                },
            );
        }
        self.play_queue_at(device_id, hardware, 0).await
    }

    /// 语音触发的歌单点播：按关键词匹配歌单并从头播放。
    pub(super) async fn auto_play_playlist(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        keyword: &str,
    ) -> AutoPlay {
        if self.stream_base().is_none() {
            log::warn!("[插件] 收到歌单点播请求，但还没记录服务地址；先在面板点一次播放");
            return AutoPlay::Failed;
        }
        let playlist = match self.resolve_fn_playlist(keyword).await {
            Ok(Some(playlist)) => playlist,
            Ok(None) => {
                log::info!("[插件] 飞牛音乐里没有匹配「{keyword}」的歌单，交给小爱处理");
                return AutoPlay::Missed;
            }
            Err(error) => {
                log::warn!("[插件] 读取飞牛歌单失败：{error}");
                return AutoPlay::Failed;
            }
        };
        log::info!("[插件] 歌单命中：{}", playlist.name);
        match self.play_playlist_guid(device_id, hardware, &playlist.guid).await {
            Ok(report) if report.ok => {
                log::info!("[插件] 歌单开始播放：{}（{}首）", playlist.name, playlist.track_count);
                AutoPlay::Played
            }
            Ok(report) => {
                log::warn!("[插件] 歌单首曲播放失败：{}", report.message);
                AutoPlay::Failed
            }
            Err(error) => {
                log::warn!("[插件] 歌单点播失败：{error}");
                AutoPlay::Failed
            }
        }
    }

    /// 播放队列里的第 `index` 首（越过末尾会回到第一首）。
    async fn play_queue_at(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        index: usize,
    ) -> Result<PlayReport, String> {
        let _gate = self.queue_gate.lock().await;
        let Some(base) = self.stream_base() else {
            return Err("还没有记录音箱可访问的服务地址，请从局域网地址打开页面后再点播".to_string());
        };
        let snapshot = {
            let mut queues = self
                .queues
                .lock()
                .map_err(|_| "播放队列被占用".to_string())?;
            let queue = queues
                .get_mut(device_id)
                .ok_or_else(|| "当前没有播放队列".to_string())?;
            if queue.tracks.is_empty() {
                return Err("播放队列为空".to_string());
            }
            let index = if index >= queue.tracks.len() { 0 } else { index };
            let token = self.next_play_token();
            queue.index = index;
            queue.play_token = token;
            queue.started_at = now_millis();
            (
                queue.tracks[index].clone(),
                token,
                index,
                queue.tracks.len(),
                queue.playlist_name.clone(),
            )
        };
        let (track, token, index, total, playlist_name) = snapshot;
        log::info!(
            "[插件] 歌单播放（{}/{}）{}：{}",
            index + 1,
            total,
            playlist_name,
            track.display_name()
        );
        let report = self
            .play_fn_track(device_id, &track, &base, hardware, Instant::now(), Vec::new())
            .await;
        if let Ok(mut slot) = self.last_play.write() {
            *slot = Some(report.clone());
        }
        if report.ok {
            self.spawn_queue_monitor(device_id, hardware, token, track.duration_ms);
        } else {
            log::warn!("[插件] 歌单曲目播放失败：{}", report.message);
        }
        Ok(report)
    }

    /// 手动上一首 / 下一首；没有队列时返回 None。
    /// 歌单队列按歌单内顺序走；单曲队列则按飞牛曲库顺序切换相邻曲目。
    pub async fn step_queue(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        delta: isize,
    ) -> Option<Result<PlayReport, String>> {
        let target = {
            let queues = self.queues.lock().ok()?;
            let queue = queues.get(device_id)?;
            if queue.tracks.is_empty() {
                return None;
            }
            if queue.playlist_guid.is_empty() {
                StepTarget::Catalog {
                    current: queue.tracks[0].guid.clone(),
                    delta,
                }
            } else {
                let total = queue.tracks.len();
                let index = if delta > 0 {
                    (queue.index + 1) % total
                } else if queue.index > 0 {
                    queue.index - 1
                } else {
                    0
                };
                StepTarget::Index(index)
            }
        };
        match target {
            StepTarget::Index(index) => Some(self.play_queue_at(device_id, hardware, index).await),
            StepTarget::Catalog { current, delta } => {
                match self.adjacent_fn_track(&current, delta).await {
                    Ok(Some(track)) => {
                        Some(self.play_single_track(device_id, hardware, track).await)
                    }
                    Ok(None) => None,
                    Err(error) => Some(Err(error)),
                }
            }
        }
    }

    fn spawn_queue_monitor(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        play_token: u64,
        duration_ms: u64,
    ) {
        let this = Arc::clone(self);
        let device = device_id.to_string();
        let hardware = hardware.to_string();
        tokio::spawn(async move {
            this.monitor_queue_track(device, hardware, play_token, duration_ms)
                .await;
        });
    }

    /// 回读这一首的播放状态；播完（或停了）就自动推下一首，最后一首则停止。
    async fn monitor_queue_track(
        self: Arc<Self>,
        device_id: String,
        hardware: String,
        play_token: u64,
        duration_ms: u64,
    ) {
        let Some(store) = self.sessions.as_ref() else {
            return;
        };
        let started = Instant::now();
        let mut last_tick = started;
        let mut last_position: i64 = -1;
        let mut saw_playing = false;
        let mut playing_elapsed_ms: u64 = 0;
        let mut ticks: u64 = 0;

        loop {
            tokio::time::sleep(MONITOR_INTERVAL).await;
            let now = Instant::now();
            let delta = now.duration_since(last_tick).as_millis() as u64;
            last_tick = now;
            ticks += 1;
            if now.duration_since(started) > MONITOR_MAX {
                return;
            }
            if self.queue_play_token(&device_id) != Some(play_token) {
                return;
            }
            let status = match store.play_status(&device_id).await {
                Ok(value) => value,
                Err(error) => {
                    log::debug!("[插件] 歌单状态回读失败：{}", error.detail);
                    continue;
                }
            };
            // 部分型号（LX06）推流后不回 audio_id，只给 status=1 / position=-1；
            // 此时把「播放中且 audio_id 为空」也视为在放我们的流。
            let ours = status.ours() || status.audio_id.is_empty();
            if status.playing() && ours {
                if !saw_playing {
                    log::info!(
                        "[插件] 队列监控开始：status={} audio_id='{}' pos={} dur={}",
                        status.status,
                        status.audio_id,
                        status.position,
                        status.duration
                    );
                }
                saw_playing = true;
                playing_elapsed_ms = playing_elapsed_ms.saturating_add(delta);
                let mut ended = false;
                if status.position >= 0 {
                    let position = status.position;
                    if duration_ms > 0 && position >= duration_ms as i64 - 700 {
                        ended = true;
                    }
                    if last_position >= 2000 && position + 1500 < last_position {
                        // 进度大幅回退：正常是播完循环从头开始；中途暂停恢复则重新对齐。
                        if duration_ms == 0
                            || last_position >= (duration_ms as i64 * 3 / 4).max(2000)
                        {
                            ended = true;
                        } else {
                            playing_elapsed_ms = position.max(0) as u64;
                        }
                    }
                    if ended {
                        log::info!(
                            "[插件] 歌单曲目播完（位置 {}ms / {}ms）：{}",
                            position,
                            duration_ms,
                            device_id
                        );
                    } else {
                        last_position = position;
                    }
                } else if duration_ms > 0 && playing_elapsed_ms >= duration_ms.saturating_sub(700) {
                    ended = true;
                    log::info!(
                        "[插件] 歌单曲目播完（按已播时长 {}ms / {}ms）：{}",
                        playing_elapsed_ms,
                        duration_ms,
                        device_id
                    );
                } else if duration_ms == 0
                    && last_position >= 5000
                    && status.position >= 0
                    && status.position + 2000 < last_position
                {
                    ended = true;
                }
                if ended {
                    self.on_queue_track_ended(&device_id, &hardware, play_token)
                        .await;
                    return;
                }
            } else if status.status == 0 && saw_playing {
                // 音箱播放器停了：正常是曲目结束；用户说「停止」时队列已先被清空。
                log::info!("[插件] 音箱播放停止，检查歌单下一首：{}", device_id);
                self.on_queue_track_ended(&device_id, &hardware, play_token)
                    .await;
                return;
            } else if !saw_playing && ticks <= 2 {
                log::info!(
                    "[插件] 队列监控等待播放：status={} audio_id='{}' pos={} dur={}",
                    status.status,
                    status.audio_id,
                    status.position,
                    status.duration
                );
            }
        }
    }

    async fn on_queue_track_ended(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        play_token: u64,
    ) {
        let decision = {
            let Ok(mut queues) = self.queues.lock() else {
                return;
            };
            let Some(queue) = queues.get_mut(device_id) else {
                return;
            };
            if queue.play_token != play_token {
                return;
            }
            let next = queue.index + 1;
            if next >= queue.tracks.len() {
                let name = queue.playlist_name.clone();
                let _ = queues.remove(device_id);
                Err(name)
            } else {
                Ok(next)
            }
        };
        match decision {
            Ok(next) => {
                if let Err(error) = self.play_queue_at(device_id, hardware, next).await {
                    log::warn!("[插件] 自动播放下一首失败：{error}");
                }
            }
            Err(name) => {
                if name == "单曲点播" {
                    log::info!("[插件] 单曲播放完毕，已自动停止");
                } else {
                    log::info!("[插件] 歌单播放完毕：{name}");
                }
                if let Some(store) = self.sessions.as_ref() {
                    let _ = store.player_op(device_id, "stop").await;
                }
            }
        }
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}
