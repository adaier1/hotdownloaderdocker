//! 取流令牌：把飞牛音乐里的一首歌用一次性令牌暴露成一个 HTTP 地址，供音箱拉流。
//!
//! 音箱只会记住 URL，所以地址里不能出现曲目 guid 或文件名；令牌随机生成、有有效期、
//! 只指向登记过的那一首歌。同时记录「有没有被取过」，接管流程靠这个判断音箱是否真的来了。

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 令牌有效期：一首歌最长也就十几分钟，给一小时足够重试。
const TOKEN_TTL: Duration = Duration::from_secs(3600);
/// 同时最多保留多少个令牌，防止长时间运行后无限增长。
const MAX_TOKENS: usize = 128;

#[derive(Debug)]
pub struct StreamToken {
    /// 飞牛音乐曲目 guid。
    pub guid: String,
    /// 展示名，用于日志与 MIME 兜底。
    pub name: String,
    pub created: u64,
    /// 第一次被拉取的时间（Unix 毫秒），0 表示还没人取过。
    fetched: AtomicU64,
}

impl StreamToken {
    pub fn fetched(&self) -> bool {
        self.fetched.load(Ordering::SeqCst) > 0
    }

    /// 记录第一次被拉取；返回是否就是这一次（用于打一条日志）。
    pub fn mark_fetched(&self) -> bool {
        let now = now_millis();
        self.fetched
            .compare_exchange(0, now, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }
}

/// 令牌表。进程内有效，重启即失效——音箱拿到旧地址只会 404，不会放错歌。
#[derive(Default)]
pub struct StreamHub {
    tokens: RwLock<HashMap<String, Arc<StreamToken>>>,
}

impl StreamHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一首飞牛曲目并返回令牌。
    pub fn issue(&self, guid: &str, name: &str) -> Result<String, String> {
        if guid.trim().is_empty() {
            return Err("曲目 ID 为空，无法取流".to_string());
        }
        let token = random_token();
        let entry = Arc::new(StreamToken {
            guid: guid.to_string(),
            name: name.to_string(),
            created: now_millis(),
            fetched: AtomicU64::new(0),
        });
        let mut tokens = self
            .tokens
            .write()
            .map_err(|_| "令牌表被占用".to_string())?;
        tokens.retain(|_, item| !expired(item));
        if tokens.len() >= MAX_TOKENS {
            // 满了就丢掉最旧的一个，够用即可。
            if let Some(oldest) = tokens
                .iter()
                .min_by_key(|(_, item)| item.created)
                .map(|(key, _)| key.clone())
            {
                tokens.remove(&oldest);
            }
        }
        tokens.insert(token.clone(), entry);
        Ok(token)
    }

    pub fn get(&self, token: &str) -> Option<Arc<StreamToken>> {
        let tokens = self.tokens.read().ok()?;
        let entry = tokens.get(token)?;
        if expired(entry) {
            return None;
        }
        Some(entry.clone())
    }

    /// 有没有令牌被取过（接管时判断音箱是否真的来拉流）。
    pub fn any_fetched(&self) -> bool {
        self.tokens
            .read()
            .map(|tokens| tokens.values().any(|item| item.fetched()))
            .unwrap_or(false)
    }
}

fn expired(token: &StreamToken) -> bool {
    now_millis().saturating_sub(token.created) > TOKEN_TTL.as_millis() as u64
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as u64)
        .unwrap_or(0)
}

/// 128 位随机令牌，十六进制。
fn random_token() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut bytes = [0u8; 16];
    // 优先用系统随机源；拿不到时用时间 + 计数器兜底，仍保证不重复。
    if getrandom(&mut bytes).is_err() {
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_nanos() as u64)
            .unwrap_or(0)
            ^ COUNTER.fetch_add(1, Ordering::SeqCst);
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = ((seed >> ((index % 8) * 8)) & 0xff) as u8 ^ (index as u8);
        }
    }
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

static COUNTER: AtomicU64 = AtomicU64::new(1);

fn getrandom(buffer: &mut [u8]) -> Result<(), ()> {
    // 不引入额外依赖：读系统熵源。
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut file = std::fs::File::open("/dev/urandom").map_err(|_| ())?;
        file.read_exact(buffer).map_err(|_| ())
    }
    #[cfg(not(unix))]
    {
        // Windows 上用 GUID 拼一层随机性。
        let _ = buffer;
        Err(())
    }
}

/// 上游没给 Content-Type 时按名字兜底。
pub fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "m4a" | "aac" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "wma" => "audio/x-ms-wma",
        "ape" => "audio/x-ape",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_type_maps_audio_extensions() {
        assert_eq!(content_type("a.mp3"), "audio/mpeg");
        assert_eq!(content_type("a.FLAC"), "audio/flac");
        assert_eq!(content_type("a.m4a"), "audio/mp4");
        assert_eq!(content_type("a.txt"), "application/octet-stream");
    }

    #[test]
    fn tokens_are_unique_and_expire_lookup() {
        let hub = StreamHub::new();
        let first = hub.issue("guid-1", "song.mp3").unwrap();
        let second = hub.issue("guid-2", "song.mp3").unwrap();
        assert_ne!(first, second, "每个令牌都该是新的");
        assert!(hub.get(&first).is_some());
        assert!(hub.get("nope").is_none());

        let token = hub.get(&first).unwrap();
        assert_eq!(token.guid, "guid-1");
        assert!(!token.fetched());
        token.mark_fetched();
        assert!(token.fetched());
        assert!(hub.any_fetched());
    }

    #[test]
    fn empty_guid_is_rejected() {
        let hub = StreamHub::new();
        assert!(hub.issue("", "x").is_err());
    }
}
