//! 小米账号插件：关联账号、读出账号里的小爱音箱、给每台音箱选一个模式。
//!
//! 只做「认识设备」这一段。推送与接管由后续阶段接上，届时读这里的模式表即可。
//! 凭据落 `data/private/xiaomi.json`，音箱模式落 `data/plugins.json` 的 `xiaomi` 段。

pub mod library;
pub mod modes;
pub mod music;
pub mod play;
pub mod poll;
pub mod queue;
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

use crate::plugins::fnmusic::FnMusicStore;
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
    /// 飞牛音乐曲库：小米音响点歌的唯一曲目来源（与飞牛音乐库插件共用账号配置）。
    fnmusic: Arc<FnMusicStore>,
    /// 飞牛音乐取流 / 拉列表用到的 music-token 缓存。
    fn_tokens: tokio::sync::Mutex<Option<music::FnToken>>,
    /// 飞牛音乐曲目列表缓存（短 TTL，扫描后主动失效）。
    track_cache: std::sync::Mutex<Option<music::TrackCache>>,
    /// 飞牛音乐歌单列表缓存（短 TTL）。
    playlist_cache: std::sync::Mutex<Option<music::PlaylistCache>>,
    /// 每台音箱的播放队列（歌单点播 / 自动下一首）。
    queues: std::sync::Mutex<HashMap<String, queue::DeviceQueue>>,
    /// 队列播放代号：每次切歌自增，旧监控任务据此退出。
    play_seq: std::sync::atomic::AtomicU64,
    /// 串行化切歌动作，避免自动下一首与手动切歌同时推流。
    queue_gate: tokio::sync::Mutex<()>,
    /// 缺歌台账（SQLite）：只记录没匹配到的歌，不再扫描本地下载目录。
    misses_db: std::sync::Mutex<Option<library::Library>>,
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

/// 规范化推流地址：留空 / 非 http(s) 视为无效；没写协议时补 `http://`。
fn normalize_stream_base(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = reqwest::Url::parse(&with_scheme).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return None;
    }
    Some(with_scheme)
}

/// 从 `HOTDOWNLOADER_BIND`（例如 `0.0.0.0:8787`）取监听端口。
fn bind_port_from(bind: Option<&str>) -> u16 {
    bind.and_then(|value| value.rsplit(':').next())
        .and_then(|port| port.trim().parse::<u16>().ok())
        .unwrap_or(8787)
}

/// 自动识别本机局域网 IP：UDP connect 不发包，只让系统按默认路由选出口网卡。
fn detect_lan_ip() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip)
    }
}

/// 小米音箱拉流地址：**不跟随浏览器 / 网页访问地址**，避免经过 FRP 等反向代理绕行。
/// 优先用 `HOTDOWNLOADER_STREAM_BASE`（Docker / 自定义端口 / 多网卡建议显式配置），
/// 否则自动探测本机默认网卡局域网 IP + 服务监听端口。
fn resolve_stream_base() -> Option<String> {
    if let Ok(raw) = std::env::var("HOTDOWNLOADER_STREAM_BASE") {
        match normalize_stream_base(&raw) {
            Some(base) => {
                log::info!("[插件] 音箱推流地址（环境变量）：{base}");
                return Some(base);
            }
            None if !raw.trim().is_empty() => {
                log::warn!("[插件] HOTDOWNLOADER_STREAM_BASE 格式无效，已回退自动识别：{raw}");
            }
            None => {}
        }
    }
    let port = bind_port_from(std::env::var("HOTDOWNLOADER_BIND").ok().as_deref());
    match detect_lan_ip() {
        Some(ip) => {
            let base = format!("http://{ip}:{port}");
            log::info!("[插件] 音箱推流地址（自动识别局域网）：{base}");
            Some(base)
        }
        None => {
            log::warn!(
                "[插件] 未能自动识别局域网地址，音箱推流不可用；请设置 HOTDOWNLOADER_STREAM_BASE=http://<本机局域网IP>:<端口>"
            );
            None
        }
    }
}

impl XiaomiStore {
    pub fn load(data_dir: &Path, fnmusic: Arc<FnMusicStore>) -> Arc<Self> {
        let plugins_path = data_dir.join("plugins.json");
        let modes = modes::read(&plugins_path);
        let polling = poll::load_polling(&plugins_path);
        let stream_base = resolve_stream_base();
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
            fnmusic,
            fn_tokens: tokio::sync::Mutex::new(None),
            track_cache: std::sync::Mutex::new(None),
            playlist_cache: std::sync::Mutex::new(None),
            queues: std::sync::Mutex::new(HashMap::new()),
            play_seq: std::sync::atomic::AtomicU64::new(0),
            queue_gate: tokio::sync::Mutex::new(()),
            misses_db: std::sync::Mutex::new(None),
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
            "queue": self.queue_view_json(),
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
        if let Ok(mut queues) = self.queues.lock() {
            queues.clear();
        }
        if let Ok(mut rows) = self.speakers.write() {
            rows.clear();
        }
        result
    }

    /// 播放一次并记下结果，供面板显示。
    pub async fn play_and_record(
        self: &Arc<Self>,
        device_id: &str,
        keyword: &str,
        base: &str,
    ) -> play::PlayReport {
        let hardware = self.hardware_of(device_id);
        let report = self.play_keyword(device_id, keyword, base, &hardware).await;
        if let Ok(mut slot) = self.last_play.write() {
            *slot = Some(report.clone());
        }
        report
    }

    /// 音箱的硬件 / 型号名：优先 hardware，缺失时用 model。
    pub fn hardware_of(&self, device_id: &str) -> String {
        let (hardware, model) = self
            .speakers
            .read()
            .ok()
            .and_then(|rows| {
                rows.iter()
                    .find(|row| row.speaker.device_id == device_id)
                    .map(|row| (row.speaker.hardware.clone(), row.speaker.model.clone()))
            })
            .unwrap_or_default();
        if hardware.is_empty() {
            model
        } else {
            hardware
        }
    }

    /// 取流：按令牌拿到文件与是否被取过。
    pub fn stream_token(&self, token: &str) -> Option<std::sync::Arc<stream::StreamToken>> {
        self.stream.get(token)
    }

    /// 借出缺歌台账；首次调用时打开数据库。只记缺歌，不再扫描本地目录。
    pub(super) fn with_misses<T>(&self, action: impl FnOnce(&library::Library) -> T) -> Option<T> {
        let mut guard = self.misses_db.lock().ok()?;
        if guard.is_none() {
            let path = self.data_dir().join("library.db");
            match library::Library::open(&path) {
                Ok(value) => {
                    log::info!("[插件] 缺歌台账已打开：{}", path.display());
                    // 每次启动清一次 30 天前的已补上记录，账本不至于无限长。
                    let removed = value.prune_misses(30);
                    if removed > 0 {
                        log::info!("[插件] 清理已补上的缺歌 {removed} 条（超过 30 天）");
                    }
                    *guard = Some(value);
                }
                Err(error) => {
                    log::warn!("[插件] 缺歌台账打开失败：{error}");
                    return None;
                }
            }
        }
        guard.as_ref().map(action)
    }

    /// 记一次缺歌（飞牛曲库没有这首）。
    pub(super) fn record_miss(&self, keyword: &str, query: &str) {
        let _ = self.with_misses(|lib| lib.record_miss(keyword, query));
    }

    /// 缺歌清单；`state` 为空表示全部。补歌结清在刷新飞牛曲库时完成。
    pub fn misses(&self, state: Option<&str>) -> Vec<library::Miss> {
        self.with_misses(|lib| lib.misses(state)).unwrap_or_default()
    }

    /// 批量清理已补上的缺歌（默认 30 天）。返回删掉的条数。
    pub fn prune_misses(&self, days: i64) -> usize {
        self.with_misses(|lib| lib.prune_misses(days)).unwrap_or(0)
    }

    /// 手动忽略一条缺歌。
    pub fn ignore_miss(&self, id: i64) -> bool {
        self.with_misses(|lib| lib.ignore_miss(id)).unwrap_or(false)
    }

    /// 停止播放（手动，或语音识别到「停止」）；同时清空歌单队列。
    pub async fn stop_playback(&self, device_id: &str) -> Result<(), String> {
        self.clear_queue(device_id);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_stream_base_from_env() {
        assert_eq!(
            normalize_stream_base(" 192.168.31.198:18087/ ").as_deref(),
            Some("http://192.168.31.198:18087")
        );
        assert_eq!(
            normalize_stream_base("https://music.example.com/").as_deref(),
            Some("https://music.example.com")
        );
        assert!(normalize_stream_base("").is_none());
        assert!(normalize_stream_base("ftp://nas:21").is_none());
    }

    #[test]
    fn parses_bind_port_with_default() {
        assert_eq!(bind_port_from(None), 8787);
        assert_eq!(bind_port_from(Some("0.0.0.0:18087")), 18087);
        assert_eq!(bind_port_from(Some("[::]:8787")), 8787);
        assert_eq!(bind_port_from(Some("bad")), 8787);
    }
}
