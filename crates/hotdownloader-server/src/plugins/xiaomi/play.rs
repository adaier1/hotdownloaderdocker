//! 点歌：曲库检索 → 取流地址 → 接管闭环。
//!
//! 闭环顺序照 TrackFerry 的实测结论（`docs/architecture.md`）：
//! 记音量 → 静音 → 并发打断小爱 → 静音下推送 → 守护窗口确认在播 → 无论成败都还音量。
//! LX06 这类型号在静音解除后会立刻断开旧流，所以音量只能在确认起播后再还。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::plugins::fnmusic::FnTrack;
use super::modes::SpeakerMode;
use super::XiaomiStore;

/// 守护窗口：推送后最多盯这么久，确认是不是真的在放我们的流。
const GUARD_WINDOW: Duration = Duration::from_secs(8);
const GUARD_TICK: Duration = Duration::from_millis(700);

/// 语音点歌的结局：放了、曲库没有、或者试了但失败。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoPlay {
    Played,
    /// 曲库里没有匹配的歌——这时不动音箱，让小爱自己处理。
    Missed,
    Failed,
}

/// 一步操作的结果，用于页面上解释「为什么没出声」。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayStep {
    pub name: &'static str,
    pub ok: bool,
    pub ms: u64,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayReport {
    pub ok: bool,
    pub message: String,
    /// 选中的文件。
    pub file: String,
    /// 推送的地址，便于排查音箱能否访问。
    pub url: String,
    pub total_ms: u64,
    /// 音箱有没有真的来拉这个流。false 通常是防火墙没放行，或地址音箱访问不到。
    pub fetched: bool,
    pub steps: Vec<PlayStep>,
}

impl XiaomiStore {
    fn empty_play_report(started: Instant, message: String) -> PlayReport {
        PlayReport {
            ok: false,
            message,
            file: String::new(),
            url: String::new(),
            total_ms: started.elapsed().as_millis() as u64,
            fetched: false,
            steps: Vec::new(),
        }
    }

    /// 按关键词从飞牛音乐曲库挑一首并在音箱上播放。
    /// 单曲也走播放队列（队列里只有这一首），由同一个播放监控负责播完收尾。
    pub async fn play_keyword(
        self: &Arc<Self>,
        device_id: &str,
        keyword: &str,
        _base: &str,
        hardware: &str,
    ) -> PlayReport {
        let started = Instant::now();
        match self.resolve_fn_song(keyword).await {
            Err(error) => Self::empty_play_report(started, error),
            Ok(None) => Self::empty_play_report(
                started,
                if keyword.trim().is_empty() {
                    "飞牛音乐曲库是空的，请先把歌加入飞牛音乐曲库".into()
                } else {
                    format!("飞牛音乐曲库里没有匹配「{keyword}」的歌")
                },
            ),
            Ok(Some(song)) => match self.play_single_track(device_id, hardware, song).await {
                Ok(report) => report,
                Err(error) => Self::empty_play_report(started, error),
            },
        }
    }

    /// 已经选好飞牛曲目：签发取流令牌 → 拼出本服务地址 → 接管闭环。
    pub(super) async fn play_fn_track(
        &self,
        device_id: &str,
        song: &FnTrack,
        base: &str,
        hardware: &str,
        started: Instant,
        mut steps: Vec<PlayStep>,
    ) -> PlayReport {
        let name = song.display_name();
        let token = match self.stream.issue(&song.guid, &name) {
            Ok(token) => token,
            Err(error) => {
                steps.push(PlayStep {
                    name: "选歌",
                    ok: false,
                    ms: started.elapsed().as_millis() as u64,
                    detail: error.clone(),
                });
                return PlayReport {
                    ok: false,
                    message: error,
                    file: name,
                    url: String::new(),
                    total_ms: started.elapsed().as_millis() as u64,
                    fetched: false,
                    steps,
                };
            }
        };
        steps.push(PlayStep {
            name: "选歌",
            ok: true,
            ms: started.elapsed().as_millis() as u64,
            detail: name.clone(),
        });
        let url = format!("{}/api/plugins/xiaomi/stream/{token}", base.trim_end_matches('/'));

        let (ok, message) = self
            .takeover(device_id, hardware, &url, &token, &mut steps, started)
            .await;
        let fetched = self
            .stream
            .get(&token)
            .map(|entry| entry.fetched())
            .unwrap_or(false);
        PlayReport {
            ok,
            message,
            file: name,
            url,
            total_ms: started.elapsed().as_millis() as u64,
            fetched,
            steps,
        }
    }

    /// 接管：静音 → 打断 → 推送 → 确认 → 还音量。
    async fn takeover(
        &self,
        device_id: &str,
        hardware: &str,
        url: &str,
        token: &str,
        steps: &mut Vec<PlayStep>,
        started: Instant,
    ) -> (bool, String) {
        let Some(store) = self.sessions.as_ref() else {
            return (false, "小米客户端不可用".into());
        };
        let mark = |steps: &mut Vec<PlayStep>, name: &'static str, ok: bool, detail: String| {
            steps.push(PlayStep {
                name,
                ok,
                ms: started.elapsed().as_millis() as u64,
                detail,
            });
        };

        // 1. 记下音量（读不到就不静音，宁可吵一点也别把音量锁死在 0）
        let status = store.play_status(device_id).await;
        let saved_volume = match &status {
            Ok(value) => value.volume,
            Err(_) => None,
        };
        mark(
            steps,
            "读状态",
            status.is_ok(),
            match &status {
                Ok(value) => format!("音量 {:?}", value.volume),
                Err(error) => error.detail.clone(),
            },
        );

        if saved_volume.is_some_and(|value| value > 0) {
            let muted = store.set_volume(device_id, 0).await;
            mark(
                steps,
                "静音",
                muted.is_ok(),
                muted.err().map(|error| error.detail).unwrap_or_default(),
            );
        }

        // 2. 打断小爱正在说的话与刚排的播放，各做两次更稳
        for _ in 0..2 {
            let _ = store.player_op(device_id, "pause").await;
            let _ = store.player_op(device_id, "stop").await;
        }
        mark(steps, "打断", true, "pause ×2 / stop ×2".into());

        // 3. 静音状态下推送
        let pushed = store.play_url(device_id, hardware, url).await;
        let push_detail = match &pushed {
            Ok(()) => format!("{}接口", if hotdownloader_xiaomi::transport::uses_music_api(hardware) { "music" } else { "url" }),
            Err(error) => error.detail.clone(),
        };
        mark(steps, "推送", pushed.is_ok(), push_detail);
        if let Err(error) = pushed {
            let _ = restore_volume(store, device_id, saved_volume).await;
            return (false, format!("推送失败：{}", error.detail));
        }

        // 4. 守护窗口：确认真的在放我们的流
        let mut confirmed = false;
        let mut last_error = String::new();
        let deadline = Instant::now() + GUARD_WINDOW;
        while Instant::now() < deadline {
            tokio::time::sleep(GUARD_TICK).await;
            // 推流场景下 play_song_detail 有时不回 audio_id、position 也一直是 -1，
            // 所以「音箱已经来取过流 + 状态是在播」也算确认。
            let fetched = self
                .stream
                .get(token)
                .map(|entry| entry.fetched())
                .unwrap_or(false);
            match store.play_status(device_id).await {
                Ok(value) if value.ours() => {
                    confirmed = true;
                    break;
                }
                Ok(value) if value.playing() && (value.position > 0 || fetched) => {
                    confirmed = true;
                    break;
                }
                Ok(value) => {
                    last_error = format!(
                        "status={} pos={} audio_id={} 取流={}",
                        value.status,
                        value.position,
                        if value.audio_id.is_empty() { "空" } else { &value.audio_id },
                        if fetched { "是" } else { "否" },
                    )
                }
                Err(error) => last_error = error.detail.clone(),
            }
            // 被小爱抢回播放器时再停一次，仍不重推（避免无限循环）
            if last_error.contains("status=0") {
                let _ = store.player_op(device_id, "stop").await;
            }
        }
        mark(
            steps,
            "确认",
            confirmed,
            if confirmed { "已确认在播".into() } else { last_error },
        );

        // 5. 无论成败都还音量
        let restored = restore_volume(store, device_id, saved_volume).await;
        mark(
            steps,
            "还音量",
            restored.is_ok(),
            restored
                .err()
                .map(|error| error.detail)
                .unwrap_or_else(|| format!("{saved_volume:?}")),
        );

        if confirmed {
            (true, "已开始播放".into())
        } else {
            (false, "推送成功但没确认到播放，检查音箱能否访问服务地址".into())
        }
    }

    /// 执行控制类口令。返回是否成功。
    ///
    /// 我们推的是单曲（REPLACE_ALL），设备自己不存在"下一首"的队列，
    /// 所以「下一首」理解成「从曲库再挑一首」；「上一首」没有历史队列，直接忽略。
    pub(super) async fn apply_control(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        control: &str,
    ) -> bool {
        let Some(store) = self.sessions.as_ref() else {
            return false;
        };
        match control {
            "pause" => store.player_op(device_id, "pause").await.is_ok(),
            "resume" => store.player_op(device_id, "play").await.is_ok(),
            "stop" => {
                self.clear_queue(device_id);
                store.player_op(device_id, "stop").await.is_ok()
            }
            "next" => match self.step_queue(device_id, hardware, 1).await {
                // 没有歌单队列时保持旧行为：从飞牛曲库随机挑一首。
                None => self.auto_play(device_id, hardware, "").await == AutoPlay::Played,
                Some(Ok(report)) => report.ok,
                Some(Err(error)) => {
                    log::warn!("[插件] 下一首失败：{error}");
                    false
                }
            },
            "previous" => match self.step_queue(device_id, hardware, -1).await {
                None => {
                    log::info!("[插件] 没有播放队列时暂不支持上一首，已忽略");
                    false
                }
                Some(Ok(report)) => report.ok,
                Some(Err(error)) => {
                    log::warn!("[插件] 上一首失败：{error}");
                    false
                }
            },
            other => {
                log::info!("[插件] 控制指令 {other} 暂不支持，已忽略");
                false
            }
        }
    }

    pub(super) fn data_dir(&self) -> PathBuf {
        self.plugins_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// 当前推流地址：由服务启动时根据环境变量或本机局域网地址确定，不复用请求 Host。
    pub fn stream_base(&self) -> Option<String> {
        self.stream_base.read().ok().and_then(|value| value.clone())
    }

    /// 语音触发的自动点歌：从飞牛音乐曲库选曲并播放；没有配置地址时只记日志，不阻断轮询。
    pub(super) async fn auto_play(
        self: &Arc<Self>,
        device_id: &str,
        hardware: &str,
        keyword: &str,
    ) -> AutoPlay {
        if self.stream_base().is_none() {
            log::warn!("[插件] 收到点歌请求，但还没记录服务地址；先在面板点一次播放");
            return AutoPlay::Failed;
        }
        let started = Instant::now();
        let song = match self.resolve_fn_song(keyword).await {
            Ok(Some(song)) => song,
            Ok(None) => {
                log::info!("[插件] 飞牛曲库没有匹配「{keyword}」，交给小爱处理");
                let message = if keyword.trim().is_empty() {
                    "飞牛音乐曲库是空的".to_string()
                } else {
                    format!("飞牛音乐曲库里没有匹配「{keyword}」的歌")
                };
                let report = Self::empty_play_report(started, message);
                if let Ok(mut slot) = self.last_play.write() {
                    *slot = Some(report);
                }
                return AutoPlay::Missed;
            }
            Err(error) => {
                log::warn!("[插件] 飞牛音乐曲库不可用：{error}");
                let report = Self::empty_play_report(started, error);
                if let Ok(mut slot) = self.last_play.write() {
                    *slot = Some(report);
                }
                return AutoPlay::Failed;
            }
        };
        // 单曲同样建立单首队列，播完由队列监控自动停止；切歌则按曲库顺序换下一首。
        let report = match self.play_single_track(device_id, hardware, song).await {
            Ok(report) => report,
            Err(error) => Self::empty_play_report(started, error),
        };
        if let Ok(mut slot) = self.last_play.write() {
            *slot = Some(report.clone());
        }
        if report.ok {
            log::info!("[插件] 语音点歌成功：{}（{}ms）", report.file, report.total_ms);
            AutoPlay::Played
        } else {
            log::warn!("[插件] 语音点歌失败：{}", report.message);
            AutoPlay::Failed
        }
    }
}

async fn restore_volume(
    store: &hotdownloader_xiaomi::SessionStore,
    device_id: &str,
    volume: Option<i64>,
) -> Result<(), hotdownloader_xiaomi::Error> {
    let Some(volume) = volume.filter(|value| *value >= 0) else {
        return Ok(());
    };
    let mut last = Ok(());
    for _ in 0..3 {
        match store.set_volume(device_id, volume).await {
            Ok(()) => return Ok(()),
            Err(error) => last = Err(error),
        }
    }
    last
}

impl XiaomiStore {
    /// 音箱是否处于可用户接管的模式。
    pub(super) fn takeover_ready(&self, device_id: &str) -> bool {
        self.speakers
            .read()
            .map(|rows| {
                rows.iter()
                    .any(|row| row.speaker.device_id == device_id && row.mode == SpeakerMode::Takeover)
            })
            .unwrap_or(false)
    }
}
