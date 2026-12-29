//! 插件运行时。当前有两个插件：飞牛音乐曲库自动扫描、小米音响。
//!
//! 下载、上传、删除、重命名音乐后把触发写入内存队列，由后台任务按配置决定立即
//! 或延迟执行；另有独立的定时扫描开关按固定间隔执行，避免连续操作把扫描请求打爆。

pub mod fnmusic;
pub mod xiaomi;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use fnmusic::{FnMusicStore, ScanMode, ScanReport};
use tokio::sync::Notify;
use xiaomi::XiaomiStore;

/// 触发来源，用于结果展示与日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Download,
    Upload,
    Delete,
    /// 曲库中修改歌名（文件改名成功）。
    Rename,
    Manual,
    Schedule,
}

impl Trigger {
    pub fn label(self) -> &'static str {
        match self {
            Trigger::Download => "下载完成",
            Trigger::Upload => "上传完成",
            Trigger::Delete => "删除音乐",
            Trigger::Rename => "重命名音乐",
            Trigger::Manual => "手动触发",
            Trigger::Schedule => "定时扫描",
        }
    }
}

struct Pending {
    due: Instant,
    trigger: Trigger,
}

pub struct PluginRuntime {
    fnmusic: Arc<FnMusicStore>,
    /// 小米音响：扫码登录、音箱列表与模式。
    xiaomi: Arc<XiaomiStore>,
    pending: Mutex<Option<Pending>>,
    /// 定时扫描最近一次执行时间；配置改变间隔后立即按新值计算。
    last_periodic: Mutex<Option<Instant>>,
    wake: Notify,
}

impl PluginRuntime {
    pub fn start(data_dir: &std::path::Path) -> Arc<Self> {
        let fnmusic = Arc::new(FnMusicStore::load(data_dir));
        let xiaomi = XiaomiStore::load(data_dir, fnmusic.clone());
        // 已有关联账号时后台读一次音箱，不阻塞服务启动。
        xiaomi.warm_up();
        let runtime = Arc::new(Self {
            fnmusic,
            xiaomi,
            pending: Mutex::new(None),
            last_periodic: Mutex::new(None),
            wake: Notify::new(),
        });
        let worker = runtime.clone();
        tokio::spawn(async move { worker.run_loop().await });
        runtime
    }

    pub fn fnmusic(&self) -> &FnMusicStore {
        &self.fnmusic
    }

    pub fn xiaomi(&self) -> &Arc<XiaomiStore> {
        &self.xiaomi
    }

    /// 下载 / 上传 / 删除 / 重命名完成后调用；按配置决定是否以及何时扫描。
    /// 重命名始终触发（不受「删除时也触发扫描」开关影响）。
    pub fn notify(&self, trigger: Trigger) {
        let config = self.fnmusic.config();
        if !config.enabled {
            return;
        }
        if trigger == Trigger::Delete && !config.scan_on_delete {
            return;
        }
        let due = match config.scan_mode {
            ScanMode::Immediate => Instant::now(),
            ScanMode::Delay => Instant::now() + Duration::from_secs(config.delay_seconds.max(1)),
            // 定时模式下任务完成不额外触发。
            ScanMode::Schedule => return,
        };
        // 延迟模式内连续触发只保留最后一次的时间，自然合并成一次扫描。
        *self.pending.lock().unwrap() = Some(Pending { due, trigger });
        self.wake.notify_one();
    }

    /// 手动立即扫描并等待结果。
    pub async fn scan_now(&self, trigger: Trigger) -> ScanReport {
        self.run_once(trigger).await
    }

    async fn run_loop(self: Arc<Self>) {
        loop {
            tokio::select! {
                _ = self.wake.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(1)) => {}
            }
            self.tick().await;
        }
    }

    async fn tick(&self) {
        let config = self.fnmusic.config();
        let now = Instant::now();
        let mut fire: Option<Trigger> = None;

        {
            let mut pending = self.pending.lock().unwrap();
            if let Some(entry) = pending.as_ref() {
                if entry.due <= now {
                    fire = Some(entry.trigger);
                    *pending = None;
                }
            }
        }

        {
            let mut last = self.last_periodic.lock().unwrap();
            if config.enabled && config.schedule_enabled {
                match *last {
                    None => *last = Some(now),
                    Some(fired)
                        if now.duration_since(fired)
                            >= Duration::from_secs(config.interval_minutes.max(1) * 60) =>
                    {
                        // 手动扫描与定时撞在一起时以定时为准，避免同秒扫两次。
                        if fire.is_none() {
                            fire = Some(Trigger::Schedule);
                        }
                        *last = Some(now);
                    }
                    _ => {}
                }
            } else {
                *last = None;
            }
        }

        if let Some(trigger) = fire {
            self.run_once(trigger).await;
        }
    }

    async fn run_once(&self, trigger: Trigger) -> ScanReport {
        let config = self.fnmusic.config();
        let at = now_millis();
        let result = if trigger == Trigger::Schedule {
            fnmusic::run_scheduled_scan(&config).await
        } else {
            fnmusic::run_scan(&config).await
        };
        let (success, message) = match result {
            Ok(message) => (true, message),
            Err(error) => (false, error),
        };
        if success {
            log::info!("[插件] 飞牛音乐扫描（{}）：{}", trigger.label(), message);
        } else {
            log::warn!("[插件] 飞牛音乐扫描（{}）失败：{}", trigger.label(), message);
        }
        let report = ScanReport {
            at,
            success,
            message,
            trigger: trigger.label().to_string(),
        };
        self.fnmusic.record(report.clone());
        // 飞牛曲库可能新增了歌曲，清掉小米点歌的曲目缓存，下次点歌重新拉取。
        self.xiaomi.invalidate_music_cache();
        report
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn runtime_with_config(
        name: &str,
        config: serde_json::Value,
    ) -> (Arc<PluginRuntime>, std::path::PathBuf) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "hotdownloader-plugins-{name}-{nonce}-{}",
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = serde_json::to_vec(&json!({ "fnmusic": config })).unwrap();
        std::fs::write(dir.join("plugins.json"), bytes).unwrap();
        let fnmusic = Arc::new(FnMusicStore::load(&dir));
        let xiaomi = XiaomiStore::load(&dir, fnmusic.clone());
        let runtime = Arc::new(PluginRuntime {
            fnmusic,
            xiaomi,
            pending: Mutex::new(None),
            last_periodic: Mutex::new(None),
            wake: Notify::new(),
        });
        (runtime, dir)
    }

    fn pending_trigger(runtime: &PluginRuntime) -> Option<Trigger> {
        runtime
            .pending
            .lock()
            .unwrap()
            .as_ref()
            .map(|entry| entry.trigger)
    }

    #[test]
    fn rename_triggers_scan_independently_of_delete_toggle() {
        let (runtime, dir) = runtime_with_config(
            "rename",
            json!({
                "enabled": true,
                "baseUrl": "http://127.0.0.1:1",
                "username": "user",
                "password": "secret",
                "scanMode": "immediate",
                "scanOnDelete": false
            }),
        );
        runtime.notify(Trigger::Delete);
        assert_eq!(pending_trigger(&runtime), None);
        runtime.notify(Trigger::Rename);
        assert_eq!(pending_trigger(&runtime), Some(Trigger::Rename));
        assert_eq!(Trigger::Rename.label(), "重命名音乐");
        drop(runtime);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn disabled_plugin_ignores_rename_trigger() {
        let (runtime, dir) =
            runtime_with_config("disabled", json!({ "enabled": false }));
        runtime.notify(Trigger::Rename);
        assert_eq!(pending_trigger(&runtime), None);
        drop(runtime);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
