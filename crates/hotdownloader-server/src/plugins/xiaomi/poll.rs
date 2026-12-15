//! 对话轮询：读音箱听到了什么，并控制读取频率避免被小米限流。
//!
//! 语音点歌没有回调通道，只能靠轮询对话记录。轮询天然容易把接口打急，所以这里
//! 把「多久读一次、没人说话时放慢、被限流时一起等」做成可调参数，默认偏保守。

use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{Local, Timelike};
use hotdownloader_xiaomi::{Error, ErrorKind, CODE_HICCUP};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::modes::{self, SpeakerMode};
use super::XiaomiStore;

/// 读出记录后保留多少条给页面看。
const HEARD_CAPACITY: usize = 100;
/// 去重表上限，超过就整体清空（记录本身不会再被读到）。
const SEEN_CAPACITY: usize = 1000;
/// 放慢后允许的间隔档位，与设置页下拉保持一致。
pub const IDLE_INTERVALS: [u64; 5] = [6, 10, 15, 20, 30];
/// 睡眠期间最多睡这么久就醒来重新看一眼设置，避免改完要等一整夜。
const SLEEP_CHECK: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PollSettings {
    /// 听音箱说的话：关闭后后台完全不读。
    pub enabled: bool,
    /// 多久读一次（秒）。
    pub interval_secs: u64,
    /// 没人说话时放慢读取。
    pub idle_slowdown: bool,
    /// 多久没有新内容才放慢（秒）。
    pub idle_after_secs: u64,
    /// 放慢后的间隔（秒）。
    pub idle_interval_secs: u64,
    /// 被限流时所有音箱一起等。
    pub respect_rate_limit: bool,
    /// 退避时长（秒）。
    pub backoff_secs: u64,
    /// 每次读几条。
    pub limit: u32,
    /// 睡眠停止：在这个时段内完全不发请求。
    pub sleep_enabled: bool,
    /// 睡眠开始时间，`HH:MM`。
    pub sleep_start: String,
    /// 睡眠结束时间，`HH:MM`；小于开始时间表示跨零点。
    pub sleep_end: String,
}

impl Default for PollSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_secs: 1,
            idle_slowdown: true,
            idle_after_secs: 60,
            idle_interval_secs: 6,
            respect_rate_limit: true,
            backoff_secs: 60,
            limit: 5,
            sleep_enabled: false,
            sleep_start: "23:00".into(),
            sleep_end: "07:30".into(),
        }
    }
}

impl PollSettings {
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=30).contains(&self.interval_secs) {
            return Err("读取间隔需在 1–30 秒之间".into());
        }
        // 放慢间隔只给几档，避免用户填出一个和正常间隔差不多的值。
        if !(10..=600).contains(&self.idle_after_secs) {
            return Err("多久没内容才放慢需在 10–600 秒之间".into());
        }
        if !IDLE_INTERVALS.contains(&self.idle_interval_secs) {
            return Err("放慢后的间隔只能是 6、10、15、20、30 秒".into());
        }
        if self.idle_slowdown && self.idle_interval_secs <= self.interval_secs {
            return Err("放慢后的间隔要大于正常间隔".into());
        }
        if !(10..=600).contains(&self.backoff_secs) {
            return Err("退避时长需在 10–600 秒之间".into());
        }
        if !(1..=20).contains(&self.limit) {
            return Err("每次读取条数需在 1–20 之间".into());
        }
        if self.sleep_enabled {
            let start = parse_clock(&self.sleep_start)
                .ok_or_else(|| "停读开始时间格式应为 HH:MM".to_string())?;
            let end = parse_clock(&self.sleep_end)
                .ok_or_else(|| "停读结束时间格式应为 HH:MM".to_string())?;
            if start == end {
                return Err("停读开始与结束时间不能相同".into());
            }
        }
        Ok(())
    }

    pub fn merge(&mut self, payload: &Value) -> Result<(), String> {
        if let Some(value) = payload.get("enabled").and_then(Value::as_bool) {
            self.enabled = value;
        }
        if let Some(value) = payload.get("intervalSecs").and_then(Value::as_u64) {
            self.interval_secs = value;
        }
        if let Some(value) = payload.get("idleSlowdown").and_then(Value::as_bool) {
            self.idle_slowdown = value;
        }
        if let Some(value) = payload.get("idleAfterSecs").and_then(Value::as_u64) {
            self.idle_after_secs = value;
        }
        if let Some(value) = payload.get("idleIntervalSecs").and_then(Value::as_u64) {
            self.idle_interval_secs = value;
        }
        if let Some(value) = payload.get("respectRateLimit").and_then(Value::as_bool) {
            self.respect_rate_limit = value;
        }
        if let Some(value) = payload.get("backoffSecs").and_then(Value::as_u64) {
            self.backoff_secs = value;
        }
        if let Some(value) = payload.get("limit").and_then(Value::as_u64) {
            self.limit = value as u32;
        }
        if let Some(value) = payload.get("sleepEnabled").and_then(Value::as_bool) {
            self.sleep_enabled = value;
        }
        if let Some(value) = payload.get("sleepStart").and_then(Value::as_str) {
            self.sleep_start = value.to_string();
        }
        if let Some(value) = payload.get("sleepEnd").and_then(Value::as_str) {
            self.sleep_end = value.to_string();
        }
        self.validate()
    }

    /// 现在是否处于睡眠时段；在的话给出距离结束还有多久。
    pub fn sleep_remaining(&self) -> Option<Duration> {
        if !self.sleep_enabled {
            return None;
        }
        let start = parse_clock(&self.sleep_start)?;
        let end = parse_clock(&self.sleep_end)?;
        let now = Local::now();
        let minutes = now.hour() * 60 + now.minute();
        if !in_window(minutes, start, end) {
            return None;
        }
        // 跨零点的窗口要做一次取模。
        let left = (end + 24 * 60 - minutes) % (24 * 60);
        let left = if left == 0 { 24 * 60 } else { left };
        // 向上取整到整分再补几秒，避免刚好卡在边界上来回抖。
        Some(Duration::from_secs(left as u64 * 60 + 5))
    }

    /// 睡眠结束时对应的本地钟点，给页面显示「08:00 恢复」。
    pub fn sleep_end_label(&self) -> String {
        self.sleep_end.clone()
    }
}

/// 下一拍等多久：安静够久就用放慢间隔，否则按正常间隔。
fn idle_wait(settings: &PollSettings, silent_ms: u64) -> u64 {
    if settings.idle_slowdown && silent_ms >= settings.idle_after_secs * 1000 {
        settings.idle_interval_secs
    } else {
        settings.interval_secs
    }
}

/// `HH:MM` → 当天的分钟数。
fn parse_clock(text: &str) -> Option<u32> {
    let (hour, minute) = text.trim().split_once(':')?;
    let hour: u32 = hour.trim().parse().ok()?;
    let minute: u32 = minute.trim().parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(hour * 60 + minute)
}

/// 判断当前时刻是否落在窗口内；`start > end` 表示跨零点。
fn in_window(now: u32, start: u32, end: u32) -> bool {
    if start == end {
        return false;
    }
    if start < end {
        now >= start && now < end
    } else {
        now >= start || now < end
    }
}

/// 一条「音箱听到了什么」。
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeardRecord {
    pub device_id: String,
    pub device_name: String,
    /// 小米记录的识别时间（Unix 毫秒）。
    pub at: i64,
    pub query: String,
    pub answer: String,
    /// 小爱是否真的开始放音频了。
    pub audio: bool,
    /// 这句口令被识别成什么；不是点歌指令时为 None。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intent: Option<hotdownloader_xiaomi::Intent>,
    /// 这一句最后由我们接管播放（走本地曲库），而不是小爱自己放。
    pub played_by_us: bool,
    /// 这一句想点歌，但曲库里没有匹配的歌，最终由小爱处理。
    pub library_missed: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollState {
    pub enabled: bool,
    /// 是否处于睡眠时段（完全停止请求）。
    pub sleeping: bool,
    /// 睡眠结束的时间点（Unix 毫秒），睡眠中才有意义。
    pub sleep_until: u64,
    /// 上一次轮询的时间（Unix 毫秒）。
    pub last_at: u64,
    /// 下一次轮询的时间。
    pub next_at: u64,
    /// 退避到什么时候；0 表示没有退避。
    pub backoff_until: u64,
    pub last_error: String,
    pub reads: u64,
    pub heard: u64,
    /// 这一轮「安静」从什么时候开始（Unix 毫秒）；0 表示刚读到过新内容。
    pub idle_since: u64,
}

impl XiaomiStore {
    pub fn polling(&self) -> PollSettings {
        self.polling.read().map(|value| value.clone()).unwrap_or_default()
    }

    pub fn poll_state(&self) -> PollState {
        self.poll_state.read().map(|value| value.clone()).unwrap_or_default()
    }

    pub fn heard(&self) -> Vec<HeardRecord> {
        self.heard.read().map(|value| value.clone()).unwrap_or_default()
    }

    /// 语音点歌面板要的全部状态。
    pub fn listening_view(&self) -> Value {
        json!({
            "settings": self.polling(),
            "state": self.poll_state(),
            "records": self.heard(),
        })
    }

    pub fn apply_polling(&self, payload: &Value) -> Result<PollSettings, String> {
        let mut next = self.polling();
        next.merge(payload)?;
        modes::update_xiaomi(&self.plugins_path, |section| {
            section["polling"] = serde_json::to_value(&next).unwrap_or(Value::Null);
        })?;
        if let Ok(mut guard) = self.polling.write() {
            *guard = next.clone();
        }
        // 改完立刻生效，不用等当前这一拍睡醒。
        self.poll_wake.notify_waiters();
        Ok(next)
    }

    /// 手动读一次（页面上的「立刻读一次」）。
    pub async fn read_now(&self, limit: Option<u32>) -> Result<Vec<HeardRecord>, String> {
        let settings = self.polling();
        let limit = limit.unwrap_or(settings.limit).clamp(1, 20);
        let speakers = self.active_speakers();
        if speakers.is_empty() {
            return Err("没有处于「观察」或「接管」的音箱".into());
        }
        for (device_id, name, hardware) in speakers {
            if let Err(error) = self
                .read_conversations(&device_id, &name, &hardware, limit)
                .await
            {
                self.note_error(&error);
                return Err(error.detail);
            }
        }
        Ok(self.heard())
    }

    /// 后台轮询循环。关闭时每 5 秒看一次设置，改动能马上生效。
    pub fn start_poller(self: &std::sync::Arc<Self>) {
        let this = self.clone();
        tokio::spawn(async move { this.poll_loop().await });
    }

    async fn poll_loop(self: std::sync::Arc<Self>) {
        loop {
            let settings = self.polling();
            if !settings.enabled || !self.linked() {
                self.mark_idle();
                self.wait(Duration::from_secs(5)).await;
                continue;
            }
            // 夜间停读时段内一个请求都不发，只留一条浅睡循环等到点。
            if let Some(remaining) = settings.sleep_remaining() {
                let now = hotdownloader_xiaomi::client::now_millis();
                self.update_state(|state| {
                    state.enabled = true;
                    state.sleeping = true;
                    state.sleep_until = now + remaining.as_millis() as u64;
                    state.next_at = now + remaining.as_millis() as u64;
                    state.backoff_until = 0;
                    state.idle_since = 0;
                });
                self.wait(remaining.min(SLEEP_CHECK)).await;
                continue;
            }
            self.poll_once(&settings).await;
        }
    }

    async fn poll_once(self: &std::sync::Arc<Self>, settings: &PollSettings) {
        let speakers = self.active_speakers();
        if speakers.is_empty() {
            self.wait(Duration::from_secs(10)).await;
            return;
        }

        let mut fresh = 0usize;
        let mut upstream_failed = false;
        for (device_id, name, hardware) in speakers {
            match self
                .read_conversations(&device_id, &name, &hardware, settings.limit)
                .await
            {
                Ok(added) => {
                    fresh += added.len();
                    if !added.is_empty() {
                        log::info!("[插件] 小爱听到 {} 条新对话（{name}）", added.len());
                        self.dispatch_intents(&device_id, &hardware, &added);
                    }
                }
                Err(error) => {
                    // 令牌失效时整轮停下：继续读只会把错误刷满日志。
                    if error.kind == ErrorKind::Auth {
                        self.note_error(&error);
                        return;
                    }
                    if error.kind == ErrorKind::Upstream {
                        upstream_failed = true;
                    }
                    self.note_error(&error);
                }
            }
        }

        let now = hotdownloader_xiaomi::client::now_millis();
        // 「安静了多久」按真实秒数算，不再按轮次：间隔改成 1 秒后按轮次会瞬间降频。
        let idle_since = if fresh > 0 {
            0
        } else {
            let previous = self.poll_state().idle_since;
            if previous == 0 {
                now
            } else {
                previous
            }
        };
        let silent_ms = if idle_since == 0 {
            0
        } else {
            now.saturating_sub(idle_since)
        };

        let mut wait = Duration::from_secs(idle_wait(settings, silent_ms));
        let mut backoff_until = 0;
        if upstream_failed && settings.respect_rate_limit {
            // 一台被限流，全部一起等：继续轮询只会让退避时间越来越长。
            wait = Duration::from_secs(settings.backoff_secs);
            backoff_until = now + settings.backoff_secs * 1000;
        }

        self.update_state(|state| {
            state.enabled = true;
            state.sleeping = false;
            state.sleep_until = 0;
            state.last_at = now;
            state.next_at = now + wait.as_millis() as u64;
            state.backoff_until = backoff_until;
            state.idle_since = idle_since;
        });
        self.wait(wait).await;
    }

    /// 读音箱对话并把新出现的记录收进内存。
    async fn read_conversations(
        &self,
        device_id: &str,
        name: &str,
        hardware: &str,
        limit: u32,
    ) -> Result<Vec<HeardRecord>, Error> {
        let store = self
            .sessions
            .as_ref()
            .ok_or_else(|| Error::new(ErrorKind::Protocol, "小米客户端不可用"))?;

        let mut retried = false;
        loop {
            match store.conversations(device_id, hardware, limit).await {
                Ok(records) => {
                    self.update_state(|state| state.reads = state.reads.saturating_add(1));
                    return Ok(self.absorb(device_id, name, &records));
                }
                // 小米偶发的 999：立刻重读，按它的说明不要降速。
                Err(error) if error.code == CODE_HICCUP && !retried => {
                    retried = true;
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// 去重后插入，新的排在前面。
    fn absorb(
        &self,
        device_id: &str,
        name: &str,
        records: &[hotdownloader_xiaomi::Conversation],
    ) -> Vec<HeardRecord> {
        let Ok(mut seen) = self.seen.lock() else {
            return Vec::new();
        };
        let mut added = Vec::new();
        for record in records {
            let key = record.key();
            if key.is_empty() || !seen.insert(key.clone()) {
                continue;
            }
            let intent = hotdownloader_xiaomi::intent::parse(&record.query);
            added.push(HeardRecord {
                device_id: device_id.to_string(),
                device_name: name.to_string(),
                at: record.at,
                query: record.query.clone(),
                answer: record.answer.clone(),
                audio: record.started_audio(),
                intent: intent.music().then_some(intent),
                played_by_us: self.played_keys.read().map(|keys| {
                    keys.contains(&super::played_key(device_id, record.at, &record.query))
                }).unwrap_or(false),
                library_missed: false,
            });
        }
        let count = added.len();
        if count == 0 {
            return Vec::new();
        }
        if seen.len() > SEEN_CAPACITY {
            seen.clear();
        }
        drop(seen);

        if let Ok(mut heard) = self.heard.write() {
            for record in added.iter().rev() {
                heard.insert(0, record.clone());
            }
            heard.truncate(HEARD_CAPACITY);
        }
        self.update_state(|state| state.heard = state.heard.saturating_add(count as u64));
        added
    }

    /// 标记某条记录想点歌但曲库没有（不落盘：只影响本次会话的提示）。
    fn mark_library_missed(&self, device_id: &str, at: i64, query: &str) {
        if let Ok(mut heard) = self.heard.write() {
            if let Some(item) = heard.iter_mut().find(|item| {
                item.device_id == device_id && item.at == at && item.query == query
            }) {
                item.library_missed = true;
            }
        }
    }

    /// 标记某条记录最终由我们播放，并落盘（重启后重新读到的历史记录也能留住标记）。
    fn mark_played_by_us(&self, device_id: &str, at: i64, query: &str) {
        let key = super::played_key(device_id, at, query);
        if let Ok(mut heard) = self.heard.write() {
            if let Some(item) = heard.iter_mut().find(|item| {
                item.device_id == device_id && item.at == at && item.query == query
            }) {
                item.played_by_us = true;
            }
        }
        let mut keys = match self.played_keys.write() {
            Ok(keys) => keys,
            Err(_) => return,
        };
        if !keys.insert(key) {
            return;
        }
        let mut list: Vec<String> = keys.iter().cloned().collect();
        if list.len() > 100 {
            list.sort();
            list.drain(..list.len() - 100);
        }
        let _ = super::modes::update_xiaomi(&self.plugins_path, |section| {
            section["played"] = Value::Array(
                list.iter().map(|item| Value::String(item.clone())).collect(),
            );
        });
    }

    /// 新读到的口令里如果有明确点歌，交给接管流程；观察模式只记录不动手。
    fn dispatch_intents(
        self: &std::sync::Arc<Self>,
        device_id: &str,
        hardware: &str,
        records: &[HeardRecord],
    ) {
        if !self.takeover_ready(device_id) {
            return;
        }
        for record in records {
            // 早于进程启动的口令是历史：重启后不能补播。
            if (record.at as u64) <= self.started_at {
                continue;
            }
            let Some(intent) = &record.intent else { continue };
            // 控制类：暂停 / 继续 / 停止 / 下一首，直接操作播放器，不进点歌流程。
            if intent.kind == hotdownloader_xiaomi::Kind::Control {
                let device = device_id.to_string();
                let hardware = hardware.to_string();
                let control = intent.control.clone();
                let label = intent.label();
                let this = std::sync::Arc::clone(self);
                tokio::spawn(async move {
                    let ok = this.apply_control(&device, &hardware, &control).await;
                    log::info!("[插件] 执行{label}：{}", if ok { "成功" } else { "失败或忽略" });
                });
                continue;
            }
            // 歌单点播：按关键词找飞牛音乐歌单，建立队列并从第一首开始播放。
            if let Some(playlist) = intent.playlist_keyword() {
                let playlist = playlist.to_string();
                let label = intent.label();
                log::info!("[插件] 识别到 {label}，准备点播歌单");
                let device = device_id.to_string();
                let hardware = hardware.to_string();
                let at = record.at;
                let query = record.query.clone();
                let this = std::sync::Arc::clone(self);
                tokio::spawn(async move {
                    match this.auto_play_playlist(&device, &hardware, &playlist).await {
                        super::play::AutoPlay::Played => this.mark_played_by_us(&device, at, &query),
                        super::play::AutoPlay::Missed => {
                            this.mark_library_missed(&device, at, &query);
                        }
                        super::play::AutoPlay::Failed => {}
                    }
                });
                continue;
            }
            // 只有点歌 / 歌手 / 随机才有播放目标。
            let Some(keyword) = intent.play_keyword() else {
                continue;
            };
            log::info!("[插件] 识别到 {}，准备接管", intent.label());
            let device = device_id.to_string();
            let hardware = hardware.to_string();
            let at = record.at;
            let query = record.query.clone();
            let this = std::sync::Arc::clone(self);
            tokio::spawn(async move {
                match this.auto_play(&device, &hardware, &keyword).await {
                    // 成功接管后回写标记，流程图据此把「本地曲库」那条线画成实线。
                    super::play::AutoPlay::Played => this.mark_played_by_us(&device, at, &query),
                    super::play::AutoPlay::Missed => {
                        this.mark_library_missed(&device, at, &query);
                        this.record_miss(&keyword, &query);
                    }
                    super::play::AutoPlay::Failed => {}
                }
            });
        }
    }

    /// 处于观察或接管状态的音箱，带上型号供对话接口使用。
    fn active_speakers(&self) -> Vec<(String, String, String)> {
        self.speakers
            .read()
            .map(|rows| {
                rows.iter()
                    .filter(|row| row.mode != SpeakerMode::Off)
                    .map(|row| {
                        let hardware = if row.speaker.hardware.is_empty() {
                            row.speaker.model.clone()
                        } else {
                            row.speaker.hardware.clone()
                        };
                        (
                            row.speaker.device_id.clone(),
                            row.speaker.display_name().to_string(),
                            hardware,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn note_error(&self, error: &Error) {
        log::warn!("[插件] 读取小爱对话失败：{}", error.detail);
        self.update_state(|state| state.last_error = error.detail.clone());
    }

    fn mark_idle(&self) {
        self.update_state(|state| {
            state.enabled = false;
            state.sleeping = false;
            state.sleep_until = 0;
            state.next_at = 0;
            state.backoff_until = 0;
            state.idle_since = 0;
            state.last_error.clear();
        });
    }

    fn update_state(&self, apply: impl FnOnce(&mut PollState)) {
        if let Ok(mut state) = self.poll_state.write() {
            apply(&mut state);
        }
    }

    /// 睡一会儿，但设置一改就提前醒。
    async fn wait(&self, duration: Duration) {
        let _ = tokio::time::timeout(duration, self.poll_wake.notified()).await;
    }

}

/// 供 `mod.rs` 建表用。
pub(super) fn new_seen() -> Mutex<HashSet<String>> {
    Mutex::new(HashSet::new())
}

/// 从 `plugins.json` 读出已保存的轮询设置；非法值回退默认，避免坏配置把插件卡死。
pub(super) fn load_polling(plugins_path: &Path) -> PollSettings {
    std::fs::read_to_string(plugins_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|root| serde_json::from_value::<PollSettings>(root["xiaomi"]["polling"].clone()).ok())
        .filter(|settings| settings.validate().is_ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative_and_valid() {
        let settings = PollSettings::default();
        assert!(!settings.enabled, "默认不读，避免装完就频繁请求");
        assert!(settings.idle_slowdown);
        assert!(settings.respect_rate_limit);
        assert_eq!(settings.interval_secs, 1, "默认一秒读一次");
        assert_eq!(settings.idle_after_secs, 60, "默认安静一分钟才放慢");
        assert_eq!(settings.idle_interval_secs, 6, "默认放慢到 6 秒");
        settings.validate().unwrap();
    }

    #[test]
    fn slows_down_only_after_the_silence_threshold() {
        let mut settings = PollSettings::default();
        // 默认：1 秒间隔，安静 60 秒后降到 6 秒。
        assert_eq!(idle_wait(&settings, 59_000), 1);
        assert_eq!(idle_wait(&settings, 60_000), 6);
        // 关掉放慢就永远是正常间隔。
        settings.idle_slowdown = false;
        assert_eq!(idle_wait(&settings, 600_000), 1);
        // 阈值可调：安静 10 秒就降频。
        settings.idle_slowdown = true;
        settings.idle_after_secs = 10;
        settings.interval_secs = 2;
        assert_eq!(idle_wait(&settings, 9_999), 2);
        assert_eq!(idle_wait(&settings, 10_000), 6);
    }

    #[test]
    fn rejects_out_of_range_values() {
        let mut settings = PollSettings::default();
        settings.interval_secs = 0;
        assert!(settings.validate().is_err());
        settings.interval_secs = 60;
        assert!(settings.validate().is_err());
        // 1 秒是允许的下限：用户要的就是「一秒读一次」。
        settings.interval_secs = 1;
        settings.validate().unwrap();
        // 正常间隔追平放慢间隔时必须报错，否则放慢毫无意义。
        settings.interval_secs = 6;
        assert!(settings.validate().is_err(), "放慢后必须更慢");
        // 放慢间隔只认 6/10/15/20/30 五档。
        settings.interval_secs = 3;
        settings.idle_interval_secs = 7;
        assert!(settings.validate().is_err(), "7 秒不在下拉选项里");
        settings.idle_interval_secs = 30;
        settings.idle_after_secs = 5;
        assert!(settings.validate().is_err(), "安静阈值最少 10 秒");
        settings.idle_after_secs = 60;
        settings.backoff_secs = 5;
        assert!(settings.validate().is_err());
        settings.backoff_secs = 60;
        settings.limit = 0;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn merge_reads_partial_payload() {
        let mut settings = PollSettings::default();
        settings
            .merge(&json!({ "enabled": true, "intervalSecs": 5, "limit": 8 }))
            .unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.interval_secs, 5);
        assert_eq!(settings.limit, 8);
        assert!(settings.idle_slowdown, "没提交的字段保持原值");
    }

    #[test]
    fn merge_rejects_invalid_combination() {
        let mut settings = PollSettings::default();
        let error = settings
            .merge(&json!({ "intervalSecs": 20, "idleIntervalSecs": 10 }))
            .unwrap_err();
        assert!(error.contains("放慢"));
    }

    #[test]
    fn clock_parsing_rejects_bad_values() {
        assert_eq!(parse_clock("07:30"), Some(7 * 60 + 30));
        assert_eq!(parse_clock(" 23:05 "), Some(23 * 60 + 5));
        assert_eq!(parse_clock("24:00"), None);
        assert_eq!(parse_clock("12:60"), None);
        assert_eq!(parse_clock("0730"), None);
        assert_eq!(parse_clock(""), None);
    }

    #[test]
    fn window_handles_crossing_midnight() {
        // 23:00–07:30 跨零点：晚上和凌晨都算睡眠。
        let (start, end) = (parse_clock("23:00").unwrap(), parse_clock("07:30").unwrap());
        assert!(in_window(23 * 60 + 30, start, end));
        assert!(in_window(3 * 60, start, end));
        assert!(in_window(time_of(7, 29), start, end));
        assert!(!in_window(time_of(7, 30), start, end));
        assert!(!in_window(time_of(12, 0), start, end));

        // 09:00–12:00 是普通窗口。
        let (start, end) = (parse_clock("09:00").unwrap(), parse_clock("12:00").unwrap());
        assert!(in_window(time_of(9, 0), start, end));
        assert!(!in_window(time_of(8, 59), start, end));
        assert!(!in_window(time_of(12, 0), start, end));
        // 首尾相同视为不睡眠，避免「整天静默」这种误配置。
        assert!(!in_window(time_of(10, 0), start, start));
    }

    #[test]
    fn sleep_window_requires_valid_times_when_enabled() {
        let mut settings = PollSettings::default();
        settings.sleep_enabled = true;
        settings.sleep_start = "25:00".into();
        assert!(settings.validate().is_err());
        settings.sleep_start = "23:00".into();
        settings.sleep_end = "23:00".into();
        assert!(settings
            .validate()
            .unwrap_err()
            .contains("不能相同"));
        settings.sleep_end = "07:30".into();
        settings.validate().unwrap();
        // 关闭睡眠时不校验时间，允许保留脏值。
        settings.sleep_enabled = false;
        settings.sleep_start = "写错了".into();
        settings.validate().unwrap();
    }

    fn time_of(hour: u32, minute: u32) -> u32 {
        hour * 60 + minute
    }
}
