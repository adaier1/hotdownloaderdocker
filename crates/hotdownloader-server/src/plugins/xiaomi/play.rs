//! 点歌：曲库检索 → 取流地址 → 接管闭环。
//!
//! 闭环顺序照 TrackFerry 的实测结论（`docs/architecture.md`）：
//! 记音量 → 静音 → 并发打断小爱 → 静音下推送 → 守护窗口确认在播 → 无论成败都还音量。
//! LX06 这类型号在静音解除后会立刻断开旧流，所以音量只能在确认起播后再还。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use hotdownloader_core::library::list_audio_files;
use serde::Serialize;
use serde_json::Value;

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
    /// 按关键词从曲库挑一首并在音箱上播放。
    pub async fn play_keyword(
        &self,
        device_id: &str,
        keyword: &str,
        base: &str,
        hardware: &str,
    ) -> PlayReport {
        let started = Instant::now();
        let mut steps = Vec::new();

        let Some(song) = self.pick_song(keyword) else {
            return PlayReport {
                ok: false,
                message: if keyword.trim().is_empty() {
                    "曲库是空的，先把歌下载到本地".into()
                } else {
                    format!("曲库里没有匹配「{keyword}」的歌")
                },
                file: String::new(),
                url: String::new(),
                total_ms: started.elapsed().as_millis() as u64,
                fetched: false,
                steps,
            };
        };
        steps.push(PlayStep {
            name: "选歌",
            ok: true,
            ms: started.elapsed().as_millis() as u64,
            detail: song.name.clone(),
        });

        let token = match self.stream.issue(&song.path, &song.name) {
            Ok(token) => token,
            Err(error) => {
                return PlayReport {
                    ok: false,
                    message: error,
                    file: song.name.clone(),
                    url: String::new(),
                    total_ms: started.elapsed().as_millis() as u64,
                    fetched: false,
                    steps,
                }
            }
        };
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
            file: song.name,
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
        &self,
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
            "stop" => store.player_op(device_id, "stop").await.is_ok(),
            "next" => self.auto_play(device_id, hardware, "").await == AutoPlay::Played,
            other => {
                log::info!("[插件] 控制指令 {other} 暂不支持，已忽略");
                false
            }
        }
    }

    /// 挑一首歌：优先查曲库索引（能读标签、容忍听错），索引不可用时回退到扫目录。
    fn pick_song(&self, keyword: &str) -> Option<SongFile> {
        let directory = self.download_dir()?;
        // 每次点歌前轻量同步：文件没变就不重读标签，新下载的歌立刻可选。
        let hit = self.with_library(|lib| {
            if let Err(error) = lib.sync(Path::new(&directory)) {
                log::warn!("[插件] 曲库同步失败：{error}");
            }
            lib.search(keyword)
        });
        if let Some(Some(song)) = hit {
            log::info!("[插件] 曲库命中（{}）：{}", song.reason, song.name);
            return Some(SongFile {
                name: song.name,
                path: song.path,
            });
        }
        self.pick_song_by_scan(keyword)
    }

    /// 回退路径：直接扫目录按文件名匹配。
    fn pick_song_by_scan(&self, keyword: &str) -> Option<SongFile> {
        let directory = self.download_dir()?;
        let files = list_audio_files(&directory).ok()?;
        if files.is_empty() {
            return None;
        }
        let needle = normalize_keyword(keyword);
        if needle.is_empty() {
            // 「随便放点」：按顺序取第一首，稳定可预期。
            let file = &files[0];
            return Some(SongFile {
                name: file.name.clone(),
                path: PathBuf::from(&file.path),
            });
        }
        let hit = files
            .iter()
            .find(|file| normalize_keyword(&file.name).contains(&needle))
            .or_else(|| {
                // 拆词：歌名与歌手分别命中即可（「周杰伦 晴天」能对上「晴天 - 周杰伦」）
                let parts: Vec<String> = needle
                    .split(' ')
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect();
                if parts.len() < 2 {
                    return None;
                }
                files.iter().find(|file| {
                    let name = normalize_keyword(&file.name);
                    parts.iter().all(|part| name.contains(part))
                })
            })?;
        Some(SongFile {
            name: hit.name.clone(),
            path: PathBuf::from(&hit.path),
        })
    }

    /// 下载目录来自设置文件，插件按需读取，避免和设置页的状态不一致。
    pub(super) fn download_dir(&self) -> Option<String> {
        let path = self.data_dir().join("settings.json");
        let raw = std::fs::read_to_string(path).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        value
            .get("downloadDir")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    }

    pub(super) fn data_dir(&self) -> PathBuf {
        self.plugins_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// 记住一个可从局域网访问的服务地址，自动点歌时复用。
    pub fn set_stream_base(&self, base: &str) {
        let base = base.trim_end_matches('/').to_string();
        if base.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.stream_base.write() {
            *guard = Some(base.clone());
        }
        let _ = super::modes::update_xiaomi(&self.plugins_path, |section| {
            section["streamBase"] = Value::String(base);
        });
    }

    pub fn stream_base(&self) -> Option<String> {
        self.stream_base.read().ok().and_then(|value| value.clone())
    }

    /// 语音触发的自动点歌：没有配置地址时只记一条日志，不阻断轮询。
    pub(super) async fn auto_play(
        &self,
        device_id: &str,
        hardware: &str,
        keyword: &str,
    ) -> AutoPlay {
        let Some(base) = self.stream_base() else {
            log::warn!("[插件] 收到点歌请求，但还没记录服务地址；先在面板点一次播放");
            return AutoPlay::Failed;
        };
        let report = self.play_keyword(device_id, keyword, &base, hardware).await;
        if let Ok(mut slot) = self.last_play.write() {
            *slot = Some(report.clone());
        }
        if report.ok {
            log::info!("[插件] 语音点歌成功：{}（{}ms）", report.file, report.total_ms);
            return AutoPlay::Played;
        }
        // 没选到文件 = 曲库里没有，音箱我们根本没动过。
        if report.file.is_empty() {
            log::info!("[插件] 曲库没有匹配「{keyword}」，交给小爱处理");
            AutoPlay::Missed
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

struct SongFile {
    name: String,
    path: PathBuf,
}

/// 去掉空格与常见分隔符，统一小写，便于文件名匹配。
fn normalize_keyword(text: &str) -> String {
    text.chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '-' | '_' | '.' | '·' | '(' | ')' | '[' | ']'))
        .collect::<String>()
        .to_lowercase()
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
