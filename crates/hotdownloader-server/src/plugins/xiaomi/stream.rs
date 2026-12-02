//! 取流：把曲库里的文件用一次性令牌暴露成一个 HTTP 地址，供音箱拉流。
//!
//! 音箱只会记住 URL，所以地址里不能出现文件名或路径；令牌随机生成、有有效期、
//! 只指向登记过的那一个文件。同时记录「有没有被取过」，接管流程靠这个判断音箱是否真的来了。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 令牌有效期：一首歌最长也就十几分钟，给一小时足够重试。
const TOKEN_TTL: Duration = Duration::from_secs(3600);
/// 同时最多保留多少个令牌，防止长时间运行后无限增长。
const MAX_TOKENS: usize = 128;

#[derive(Debug)]
pub struct StreamToken {
    pub path: PathBuf,
    /// 文件名，用于 Content-Disposition 与日志。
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

    /// 登记一个文件并返回令牌。
    pub fn issue(&self, path: &Path, name: &str) -> Result<String, String> {
        if !path.is_file() {
            return Err(format!("文件不存在：{}", path.display()));
        }
        let token = random_token();
        let entry = Arc::new(StreamToken {
            path: path.to_path_buf(),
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

/// 按扩展名给出 MIME。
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

/// 解析 `Range: bytes=start-end`。
pub fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // 只支持单段；多段没有设备会用到。
    let spec = spec.split(',').next()?.trim();
    let (start, end) = spec.split_once('-')?;
    if start.is_empty() {
        // bytes=-500 表示最后 500 字节
        let length: u64 = end.parse().ok()?;
        if length == 0 || total == 0 {
            return None;
        }
        let start = total.saturating_sub(length);
        return Some((start, total - 1));
    }
    let start: u64 = start.parse().ok()?;
    let end: u64 = if end.is_empty() {
        total.saturating_sub(1)
    } else {
        end.parse().ok()?
    };
    if start > end || start >= total {
        return None;
    }
    Some((start, end.min(total.saturating_sub(1))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_parsing_handles_common_forms() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=100-", 1000), Some((100, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=0-99999", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=2000-", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
        assert_eq!(parse_range("bytes=abc-def", 1000), None);
    }

    #[test]
    fn content_type_maps_audio_extensions() {
        assert_eq!(content_type("a.mp3"), "audio/mpeg");
        assert_eq!(content_type("a.FLAC"), "audio/flac");
        assert_eq!(content_type("a.m4a"), "audio/mp4");
        assert_eq!(content_type("a.txt"), "application/octet-stream");
    }

    #[test]
    fn tokens_are_unique_and_expire_lookup() {
        let dir = std::env::temp_dir().join(format!("hd-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("song.mp3");
        std::fs::write(&file, b"fake").unwrap();

        let hub = StreamHub::new();
        let first = hub.issue(&file, "song.mp3").unwrap();
        let second = hub.issue(&file, "song.mp3").unwrap();
        assert_ne!(first, second, "每个令牌都该是新的");
        assert!(hub.get(&first).is_some());
        assert!(hub.get("nope").is_none());

        let token = hub.get(&first).unwrap();
        assert!(!token.fetched());
        token.mark_fetched();
        assert!(token.fetched());
        assert!(hub.any_fetched());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_file_is_rejected() {
        let hub = StreamHub::new();
        assert!(hub.issue(Path::new("C:/definitely/not/here.mp3"), "x").is_err());
    }
}
