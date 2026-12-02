//! 小米账号插件：关联账号、读出账号里的小爱音箱、给每台音箱选一个模式。
//!
//! 只做「认识设备」这一段。推送与接管由后续阶段接上，届时读这里的模式表即可。
//! 凭据落 `data/private/xiaomi.json`，音箱模式落 `data/plugins.json` 的 `xiaomi` 段。

pub mod library;
pub mod modes;
pub mod play;
pub mod poll;
pub mod stream;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use hotdownloader_xiaomi::devices::SyncReport;
use hotdownloader_xiaomi::session::SessionStore;
use hotdownloader_xiaomi::{Client, PollOutcome, QrLogin, Session, Speaker};
use serde_json::{json, Value};

use modes::{SpeakerMode, SpeakerRow};

/// 二维码失效后再多等一会儿，覆盖「刚扫完就过期」的竞态。
const QR_GRACE: Duration = Duration::from_secs(10);
/// 轮询里连续两次真错误就判定失败，避免网络抖动把登录打断。
const MAX_POLL_FAILURES: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrState {
    /// 二维码已展示，等用户扫。
    Pending,
    /// 扫了并确认，正在换令牌、读音箱。
    Confirming,
    Linked,
    Expired,
    Failed,
}

impl QrState {
    fn as_str(self) -> &'static str {
        match self {
            QrState::Pending => "pending",
            QrState::Confirming => "confirming",
            QrState::Linked => "linked",
            QrState::Expired => "expired",
            QrState::Failed => "failed",
        }
    }
}

struct QrRuntime {
    login: QrLogin,
    state: QrState,
    error: String,
    /// 官方二维码图片的本地缓存，避免每帧都去小米取一次。
    ///
    /// 页面用 `<img>` 展示，但访问凭据走的是请求头，`<img>` 带不上，
    /// 所以这里直接给 data URL，随轮询结果一起下发。
    image_data_url: String,
}

pub struct XiaomiStore {
    plugins_path: PathBuf,
    /// 客户端初始化失败时为 None，此时插件只显示错误、不提供登录能力。
    sessions: Option<SessionStore>,
    qr: Mutex<Option<QrRuntime>>,
    modes: RwLock<HashMap<String, SpeakerMode>>,
    speakers: RwLock<Vec<SpeakerRow>>,
    last_sync: RwLock<Option<SyncReport>>,
    /// 客户端不可用时的原因，直接展示给用户。
    unavailable: Option<String>,
    /// 对话轮询参数（听歌识别）。
    polling: RwLock<poll::PollSettings>,
    poll_state: RwLock<poll::PollState>,
    /// 最近听到的对话，新的在前。
    heard: RwLock<Vec<poll::HeardRecord>>,
    /// 已吸收过的对话去重键。
    seen: Mutex<HashSet<String>>,
    /// 改完设置或手动读一次时唤醒轮询，不用等当前这一拍睡醒。
    poll_wake: tokio::sync::Notify,
    /// 取流令牌表：音箱按令牌来拉音频。
    stream: std::sync::Arc<stream::StreamHub>,
    /// 服务自己的局域网地址，推送时拼进音频 URL。
    stream_base: RwLock<Option<String>>,
    /// 最近一次点歌结果，面板直接显示。
    last_play: RwLock<Option<play::PlayReport>>,
    /// 进程启动时刻（Unix 毫秒）：早于它的口令是历史，不补播。
    started_at: u64,
    /// 已经由我们播过的记录键（deviceId|at|query），落盘保证重启后卡片不失忆。
    played_keys: RwLock<HashSet<String>>,
    /// 曲库索引（SQLite）：标签与文件名都在里面，点歌不再猜文件名。
    library: std::sync::Mutex<Option<library::Library>>,
}

/// 读出已播放记录键。
fn load_played_keys(plugins_path: &Path) -> HashSet<String> {
    let Ok(raw) = std::fs::read_to_string(plugins_path) else {
        return HashSet::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&raw) else {
        return HashSet::new();
    };
    root["xiaomi"]["played"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// 记住「这条记录是我们播的」，最多留 100 条。
pub(super) fn played_key(device_id: &str, at: i64, query: &str) -> String {
    format!("{device_id}|{at}|{query}")
}

/// 读出上次记住的服务地址。
fn load_stream_base(plugins_path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(plugins_path).ok()?;
    let root: Value = serde_json::from_str(&raw).ok()?;
    root["xiaomi"]["streamBase"]
        .as_str()
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

impl XiaomiStore {
    pub fn load(data_dir: &Path) -> Arc<Self> {
        let plugins_path = data_dir.join("plugins.json");
        let modes = modes::read(&plugins_path);
        let polling = poll::load_polling(&plugins_path);
        let stream_base = load_stream_base(&plugins_path);
        let played_keys = load_played_keys(&plugins_path);
        let session_path = data_dir.join("private").join("xiaomi.json");
        let (sessions, unavailable) = match Client::new() {
            Ok(client) => (Some(SessionStore::load(client, session_path)), None),
            Err(error) => {
                // 可选插件不该拖垮整个服务：记下来，页面提示，其余功能照常。
                log::error!("[插件] 小米 HTTP 客户端初始化失败：{}", error.detail);
                (None, Some(error.detail))
            }
        };
        Arc::new(Self {
            plugins_path,
            sessions,
            qr: Mutex::new(None),
            modes: RwLock::new(modes),
            speakers: RwLock::new(Vec::new()),
            last_sync: RwLock::new(None),
            unavailable,
            polling: RwLock::new(polling),
            poll_state: RwLock::new(poll::PollState::default()),
            heard: RwLock::new(Vec::new()),
            seen: poll::new_seen(),
            poll_wake: tokio::sync::Notify::new(),
            stream: std::sync::Arc::new(stream::StreamHub::new()),
            stream_base: RwLock::new(stream_base),
            last_play: RwLock::new(None),
            started_at: hotdownloader_xiaomi::client::now_millis(),
            played_keys: RwLock::new(played_keys),
            library: std::sync::Mutex::new(None),
        })
    }

    fn store(&self) -> Result<&SessionStore, String> {
        self.sessions.as_ref().ok_or_else(|| {
            self.unavailable
                .clone()
                .unwrap_or_else(|| "小米客户端不可用".to_string())
        })
    }

    pub fn linked(&self) -> bool {
        self.sessions
            .as_ref()
            .map(|store| store.session().is_some())
            .unwrap_or(false)
    }

    pub fn last_sync(&self) -> Option<SyncReport> {
        self.last_sync.read().ok().and_then(|guard| guard.clone())
    }

    /// 页面用的完整状态：账号、二维码、音箱列表。
    pub fn view(&self) -> Value {
        let account = self
            .sessions
            .as_ref()
            .map(|store| store.status_json())
            .unwrap_or_else(|| json!({ "linked": false }));
        let qr = self.qr_view();
        let speakers: Vec<Value> = self
            .speakers
            .read()
            .map(|rows| rows.iter().map(|row| row.to_json()).collect())
            .unwrap_or_default();
        json!({
            "streamBase": self.stream_base(),
            "lastPlay": self.last_play.read().ok().and_then(|value| value.clone()),
            "account": account,
            "qr": qr,
            "speakers": speakers,
            "lastSync": self.last_sync(),
            "listening": self.listening_view(),
        })
    }

    /// 插件卡片用的精简视图。
    pub fn card_view(&self) -> Value {
        let linked = self.linked();
        let count = self.speakers.read().map(|rows| rows.len()).unwrap_or(0);
        let account = self
            .sessions
            .as_ref()
            .map(|store| store.status_json())
            .unwrap_or_else(|| json!({ "linked": false }));
        json!({
            "enabled": linked,
            "linked": linked,
            "userId": account.get("userId").cloned().unwrap_or(Value::Null),
            "relinkRequired": account.get("relinkRequired").cloned().unwrap_or(json!(false)),
            "speakerCount": count,
            "lastSync": self.last_sync(),
        })
    }

    pub fn qr_view(&self) -> Value {
        let guard = match self.qr.lock() {
            Ok(guard) => guard,
            Err(_) => return Value::Null,
        };
        match guard.as_ref() {
            Some(qr) => json!({
                "id": qr.login.id,
                "state": qr.state.as_str(),
                "expiresAt": qr.login.expires_at,
                "hasImage": !qr.image_data_url.is_empty(),
                "imageDataUrl": qr.image_data_url,
                "error": qr.error,
            }),
            None => Value::Null,
        }
    }

    /// 开始一次扫码登录，并起后台轮询。同时只保留一个二维码。
    pub async fn start_qr(self: &Arc<Self>) -> Result<Value, String> {
        let store = self.store()?;
        let login = store.client().start_qr().await.map_err(|error| error.detail)?;
        // 官方图片优先；取不到就让前端按提示去米家 App 手动扫码，不阻断流程。
        let image_data_url = store
            .client()
            .qr_image(&login)
            .await
            .map(|(bytes, content_type)| {
                format!("data:{content_type};base64,{}", BASE64.encode(bytes))
            })
            .unwrap_or_default();
        let id = login.id.clone();
        *self.qr.lock().map_err(|_| "二维码状态被占用")? = Some(QrRuntime {
            login,
            state: QrState::Pending,
            error: String::new(),
            image_data_url,
        });
        let this = self.clone();
        tokio::spawn(async move { this.qr_poll_loop(id).await });
        Ok(self.qr_view())
    }

    /// 后台长轮询：等用户确认，确认后立刻换令牌并读音箱。
    async fn qr_poll_loop(self: Arc<Self>, id: String) {
        let mut failures = 0u32;
        loop {
            let store = match self.store() {
                Ok(store) => store,
                Err(_) => return,
            };
            let (login, state) = {
                let guard = match self.qr.lock() {
                    Ok(guard) => guard,
                    Err(_) => return,
                };
                match guard.as_ref() {
                    Some(qr) if qr.login.id == id => (qr.login.clone(), qr.state),
                    // 已被新的二维码或取消操作取代。
                    _ => return,
                }
            };
            if state != QrState::Pending {
                return;
            }
            if hotdownloader_xiaomi::client::now_millis() > login.expires_at + QR_GRACE.as_millis() as u64 {
                self.set_qr(&id, QrState::Expired, "二维码已过期");
                return;
            }

            match store.client().poll_qr(&login).await {
                Ok(PollOutcome::Waiting) => failures = 0,
                Ok(PollOutcome::Expired) => {
                    self.set_qr(&id, QrState::Expired, "二维码已过期");
                    return;
                }
                Ok(PollOutcome::Confirmed {
                    user_id,
                    c_user_id,
                    pass_token,
                }) => {
                    self.set_qr(&id, QrState::Confirming, "");
                    let session = Session {
                        user_id,
                        c_user_id,
                        pass_token,
                        device_id: login.device_id.clone(),
                        ..Default::default()
                    };
                    match store.link(session).await {
                        Ok(report) => {
                            log::info!(
                                "[插件] 小米关联成功，读出 {} 台音箱（{}）",
                                report.count,
                                report.outcome
                            );
                            self.remember_sync(report);
                            self.refresh_speakers().await;
                            self.set_qr(&id, QrState::Linked, "");
                        }
                        Err(error) => {
                            self.set_qr(
                                &id,
                                QrState::Failed,
                                &format!("扫码成功，但换取音箱服务令牌失败：{}", error.detail),
                            );
                        }
                    }
                    return;
                }
                Err(error) => {
                    failures += 1;
                    if failures >= MAX_POLL_FAILURES {
                        self.set_qr(&id, QrState::Failed, &error.detail);
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    }

    fn set_qr(&self, id: &str, state: QrState, error: &str) {
        if let Ok(mut guard) = self.qr.lock() {
            if let Some(qr) = guard.as_mut() {
                if qr.login.id == id {
                    qr.state = state;
                    if !error.is_empty() {
                        qr.error = error.to_string();
                    }
                }
            }
        }
    }

    pub fn cancel_qr(&self) {
        if let Ok(mut guard) = self.qr.lock() {
            *guard = None;
        }
    }

    /// 重新读音箱列表，并按已保存的模式组装给前端。
    pub async fn refresh_speakers(&self) -> Vec<SpeakerRow> {
        let Ok(store) = self.store() else {
            return self.speakers.read().map(|rows| rows.clone()).unwrap_or_default();
        };
        let speakers = match store.speakers().await {
            Ok(speakers) => speakers,
            Err(report) => {
                self.remember_sync(report);
                // 读不到时保留上一次的列表，不要把页面清空。
                return self.speakers.read().map(|rows| rows.clone()).unwrap_or_default();
            }
        };
        let rows = self.merge_rows(speakers);
        if let Ok(mut guard) = self.speakers.write() {
            *guard = rows.clone();
        }
        rows
    }

    /// 同步一次：重新读音箱并记录结果。
    pub async fn sync(&self) -> Value {
        let report = match self.store() {
            Ok(store) => store.sync().await,
            Err(message) => SyncReport {
                at: hotdownloader_xiaomi::client::now_millis(),
                outcome: "error".into(),
                error: message,
                error_kind: "protocol".into(),
                ..Default::default()
            },
        };
        self.remember_sync(report.clone());
        if self.store().is_ok() {
            self.refresh_speakers().await;
        }
        json!(report)
    }

    fn remember_sync(&self, report: SyncReport) {
        if let Ok(mut guard) = self.last_sync.write() {
            *guard = Some(report);
        }
    }

    fn merge_rows(&self, speakers: Vec<Speaker>) -> Vec<SpeakerRow> {
        let modes = self.modes.read().map(|map| map.clone()).unwrap_or_default();
        let mut rows: Vec<SpeakerRow> = speakers
            .into_iter()
            .map(|speaker| {
                let mode = modes
                    .get(&speaker.device_id)
                    .copied()
                    .unwrap_or(SpeakerMode::Off);
                SpeakerRow::new(speaker, mode)
            })
            .collect();
        rows.sort_by(|left, right| left.speaker.display_name().cmp(right.speaker.display_name()));
        rows
    }

    /// 设置某台音箱的模式。
    pub fn set_mode(&self, device_id: &str, mode: SpeakerMode) -> Result<(), String> {
        {
            let mut modes = self.modes.write().map_err(|_| "模式表被占用")?;
            modes.insert(device_id.to_string(), mode);
            modes::write_speakers(&self.plugins_path, &modes)?;
        }
        if let Ok(mut rows) = self.speakers.write() {
            if let Some(row) = rows.iter_mut().find(|row| row.speaker.device_id == device_id) {
                row.mode = mode;
            }
        }
        Ok(())
    }

    pub fn unlink(&self) -> Result<(), String> {
        self.cancel_qr();
        let result = self.store().and_then(|store| store.unlink());
        if let Ok(mut rows) = self.speakers.write() {
            rows.clear();
        }
        result
    }

    /// 播放一次并记下结果，供面板显示。
    pub async fn play_and_record(
        &self,
        device_id: &str,
        keyword: &str,
        base: &str,
    ) -> play::PlayReport {
        let hardware = self
            .speakers
            .read()
            .ok()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row.speaker.device_id == device_id)
                    .map(|row| row.speaker.hardware.clone())
            })
            .unwrap_or_default();
        let hardware = if hardware.is_empty() {
            self.speakers
                .read()
                .ok()
                .and_then(|rows| {
                    rows.iter()
                        .find(|row| row.speaker.device_id == device_id)
                        .map(|row| row.speaker.model.clone())
                })
                .unwrap_or_default()
        } else {
            hardware
        };
        let report = self.play_keyword(device_id, keyword, base, &hardware).await;
        if let Ok(mut slot) = self.last_play.write() {
            *slot = Some(report.clone());
        }
        report
    }

    /// 取流：按令牌拿到文件与是否被取过。
    pub fn stream_token(&self, token: &str) -> Option<std::sync::Arc<stream::StreamToken>> {
        self.stream.get(token)
    }

    /// 借出曲库索引；首次调用时打开数据库。打不开就返回 None，调用方回退到扫目录。
    pub(super) fn with_library<T>(&self, action: impl FnOnce(&library::Library) -> T) -> Option<T> {
        let mut guard = self.library.lock().ok()?;
        if guard.is_none() {
            let path = self.data_dir().join("library.db");
            match library::Library::open(&path) {
                Ok(value) => {
                    log::info!("[插件] 曲库索引已打开：{}", path.display());
                    // 每次启动清一次 30 天前的已补上记录，账本不至于无限长。
                    let removed = value.prune_misses(30);
                    if removed > 0 {
                        log::info!("[插件] 清理已补上的缺歌 {removed} 条（超过 30 天）");
                    }
                    *guard = Some(value);
                }
                Err(error) => {
                    log::warn!("[插件] 曲库索引打开失败，回退到扫目录：{error}");
                    return None;
                }
            }
        }
        guard.as_ref().map(action)
    }

    /// 记一次缺歌（曲库没有这首）。
    pub(super) fn record_miss(&self, keyword: &str, query: &str) {
        let _ = self.with_library(|lib| lib.record_miss(keyword, query));
    }

    /// 缺歌清单；`state` 为空表示全部。
    pub fn misses(&self, state: Option<&str>) -> Vec<library::Miss> {
        self.with_library(|lib| {
            // 先同步：刚下载的歌还没进索引，否则「补上了」永远结不清。
            if let Some(dir) = self.download_dir() {
                if let Err(error) = lib.sync(Path::new(&dir)) {
                    log::warn!("[插件] 曲库同步失败：{error}");
                }
            }
            let settled = lib.settle_misses();
            if settled > 0 {
                log::info!("[插件] 缺歌已入库 {settled} 条");
            }
            lib.misses(state)
        })
        .unwrap_or_default()
    }

    /// 批量清理已补上的缺歌（默认 30 天）。返回删掉的条数。
    pub fn prune_misses(&self, days: i64) -> usize {
        self.with_library(|lib| lib.prune_misses(days)).unwrap_or(0)
    }

    /// 手动忽略一条缺歌。
    pub fn ignore_miss(&self, id: i64) -> bool {
        self.with_library(|lib| lib.ignore_miss(id)).unwrap_or(false)
    }

    /// 停止播放（手动，或语音识别到「停止」）。
    pub async fn stop_playback(&self, device_id: &str) -> Result<(), String> {
        let Some(store) = self.sessions.as_ref() else {
            return Err("小米客户端不可用".into());
        };
        store
            .player_op(device_id, "stop")
            .await
            .map_err(|error| error.detail)
    }

    /// 第一台处于「接管」状态的音箱，手动点歌时当默认目标。
    pub fn first_takeover_device(&self) -> Option<String> {
        self.speakers.read().ok().and_then(|rows| {
            rows.iter()
                .find(|row| row.mode == SpeakerMode::Takeover)
                .map(|row| row.speaker.device_id.clone())
        })
    }

    pub fn last_play(&self) -> Option<play::PlayReport> {
        self.last_play.read().ok().and_then(|value| value.clone())
    }

    /// 启动时如果已有登录态，后台读一次音箱，并启动对话轮询。
    pub fn warm_up(self: &Arc<Self>) {
        if self.linked() {
            let this = self.clone();
            tokio::spawn(async move {
                this.refresh_speakers().await;
            });
        }
        // 轮询是否真的读，由 settings.enabled 决定，这里只是把循环跑起来。
        self.start_poller();
    }
}
