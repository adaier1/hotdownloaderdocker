//! 曲库辅助：飞牛音乐曲目的关键词匹配规则，以及缺歌台账（SQLite）。
//!
//! 小米音响不再读取本地下载目录，点歌完全走飞牛音乐曲库；这里只保留：
//! 1. 纯文本的归一化 / 编辑距离匹配，供飞牛曲目检索复用；
//! 2. `misses` 缺歌台账，记录语音点歌没匹配到的歌曲，补进飞牛曲库后自动结清。

use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection};

/// 缺歌台账库。
pub struct Library {
    conn: Connection,
}

impl Library {
    /// 打开（必要时创建）台账库。
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败: {error}"))?;
        }
        let conn = Connection::open(path).map_err(|error| format!("打开曲库台账失败: {error}"))?;
        let library = Self { conn };
        library.migrate()?;
        Ok(library)
    }

    /// 内存库，仅测试用。
    #[cfg(test)]
    fn in_memory() -> Self {
        let conn = Connection::open_in_memory().expect("内存库");
        let library = Self { conn };
        library.migrate().expect("建表");
        library
    }

    /// 顺序迁移：只维护缺歌台账；早期版本的 songs 表保留在旧库里但不再读写。
    fn migrate(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE IF NOT EXISTS misses (
                     id        INTEGER PRIMARY KEY,
                     key_norm  TEXT NOT NULL UNIQUE,
                     query     TEXT NOT NULL,
                     count     INTEGER NOT NULL DEFAULT 1,
                     first_at  INTEGER NOT NULL,
                     last_at   INTEGER NOT NULL,
                     state     TEXT NOT NULL DEFAULT 'pending',
                     song_id   INTEGER,
                     filled_at INTEGER
                 );
                 CREATE INDEX IF NOT EXISTS idx_misses_state ON misses(state);",
            )
            .map_err(|error| format!("建表失败: {error}"))?;
        Ok(())
    }

    // ── 缺歌台账 ───────────────────────────────────────────

    /// 记一次「想点但这首没有」。同一首歌按归一化名聚合，只累加次数。
    ///
    /// 之前补上过、现在又空了（歌被删了），会重新回到 pending；被手动忽略过的，
    /// 用户又主动点了一次，也重新打开——他显然还想要。
    pub fn record_miss(&self, keyword: &str, query: &str) -> Result<(), String> {
        let key = normalize(keyword);
        if key.is_empty() {
            return Ok(());
        }
        let now = now_millis();
        self.conn
            .execute(
                "INSERT INTO misses (key_norm, query, count, first_at, last_at, state)
                 VALUES (?1, ?2, 1, ?3, ?3, 'pending')
                 ON CONFLICT(key_norm) DO UPDATE SET
                    query = excluded.query,
                    count = misses.count + 1,
                    last_at = excluded.last_at,
                    state = 'pending',
                    filled_at = NULL",
                params![key, query, now],
            )
            .map_err(|error| format!("记录缺歌失败: {error}"))?;
        Ok(())
    }

    /// 按给定判断函数结清缺歌：飞牛曲库刷新后传「曲库里有没有这首歌」。
    /// 返回本次结清的条数。
    pub fn settle_misses_by(&self, exists: impl Fn(&str) -> bool) -> usize {
        let pending: Vec<(i64, String)> = match self
            .conn
            .prepare("SELECT id, key_norm FROM misses WHERE state = 'pending'")
            .and_then(|mut stmt| {
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                    .map(|rows| rows.flatten().collect())
            }) {
            Ok(rows) => rows,
            Err(_) => return 0,
        };
        let mut settled = 0usize;
        for (id, key) in pending {
            if exists(&key) {
                let _ = self.conn.execute(
                    "UPDATE misses SET state = 'filled', song_id = NULL, filled_at = ?2 WHERE id = ?1",
                    params![id, now_millis()],
                );
                settled += 1;
            }
        }
        settled
    }

    /// 列出缺歌。`state` 为 None 表示全部。
    pub fn misses(&self, state: Option<&str>) -> Vec<Miss> {
        let sql = match state {
            Some(_) => {
                "SELECT id, key_norm, query, count, first_at, last_at, state, filled_at
                 FROM misses WHERE state = ?1 ORDER BY last_at DESC"
            }
            None => {
                "SELECT id, key_norm, query, count, first_at, last_at, state, filled_at
                 FROM misses ORDER BY last_at DESC"
            }
        };
        let Ok(mut stmt) = self.conn.prepare(sql) else {
            return Vec::new();
        };
        let map = |row: &rusqlite::Row| {
            Ok(Miss {
                id: row.get(0)?,
                key: row.get(1)?,
                query: row.get(2)?,
                count: row.get(3)?,
                first_at: row.get(4)?,
                last_at: row.get(5)?,
                state: row.get(6)?,
                filled_at: row.get(7)?,
            })
        };
        match state {
            Some(value) => stmt
                .query_map(params![value], map)
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default(),
            None => stmt
                .query_map([], map)
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default(),
        }
    }

    /// 清理已补上且超过 `days` 天的缺歌。只删 filled，pending 和 ignored 不动。
    ///
    /// 返回删掉的条数。
    pub fn prune_misses(&self, days: i64) -> usize {
        let days = days.clamp(1, 3650);
        let cutoff = now_millis() - days * 86_400_000;
        self.conn
            .execute(
                "DELETE FROM misses WHERE state = 'filled' AND filled_at IS NOT NULL
                 AND filled_at < ?1",
                params![cutoff],
            )
            .unwrap_or(0)
    }

    /// 手动忽略一条缺歌（不删行）。
    pub fn ignore_miss(&self, id: i64) -> bool {
        self.conn
            .execute(
                "UPDATE misses SET state = 'ignored' WHERE id = ?1",
                params![id],
            )
            .map(|rows| rows > 0)
            .unwrap_or(false)
    }
}

/// 一条缺歌记录。
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Miss {
    pub id: i64,
    pub key: String,
    pub query: String,
    pub count: i64,
    pub first_at: i64,
    pub last_at: i64,
    pub state: String,
    pub filled_at: Option<i64>,
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

/// 归一化：小写、去空格与常见分隔符、去掉版本后缀。
pub fn normalize(text: &str) -> String {
    let lowered = text.to_lowercase();
    // 括号里的版本信息不参与匹配：(Live) (feat. xx) (伴奏) (1)
    let mut cleaned = String::with_capacity(lowered.len());
    let mut depth = 0i32;
    for ch in lowered.chars() {
        match ch {
            '(' | '（' | '[' | '【' => depth += 1,
            ')' | '）' | ']' | '】' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            _ => cleaned.push(ch),
        }
    }
    cleaned
        .chars()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(ch, '-' | '_' | '.' | '·' | ',' | '、' | '/' | '\\' | '~' | '+')
        })
        .collect()
}

/// 编辑距离是否不超过 `limit`（带剪枝，只关心"够不够近"）。
pub fn within_distance(left: &str, right: &str, limit: usize) -> bool {
    let a: Vec<char> = left.chars().collect();
    let b: Vec<char> = right.chars().collect();
    if a.len().abs_diff(b.len()) > limit {
        return false;
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut current = vec![i + 1];
        let mut row_min = current[0];
        for (j, cb) in b.iter().enumerate() {
            let cost = if ca == cb { 0 } else { 1 };
            let value = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + cost);
            current.push(value);
            row_min = row_min.min(value);
        }
        if row_min > limit {
            return false;
        }
        previous = current;
    }
    previous[b.len()] <= limit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn miss_ledger_aggregates_and_settles() {
        let lib = Library::in_memory();

        // 同一首没入库的歌点三次 → 一条记录，count=3
        lib.record_miss("成都", "放一首成都").unwrap();
        lib.record_miss("成都", "我想听成都").unwrap();
        lib.record_miss("成都", "成都").unwrap();
        let pending = lib.misses(Some("pending"));
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].count, 3);
        assert_eq!(pending[0].query, "成都");
        assert_eq!(pending[0].state, "pending");

        // 还没入库，结不清
        assert_eq!(lib.settle_misses_by(|_| false), 0);

        // 飞牛曲库里补进了这首歌，下次刷新自动标 filled
        assert_eq!(lib.settle_misses_by(|key| key == "成都"), 1);
        assert!(lib.misses(Some("pending")).is_empty());
        let filled = lib.misses(Some("filled"));
        assert_eq!(filled.len(), 1);
        assert!(filled[0].filled_at.is_some());
    }

    #[test]
    fn prunes_only_old_filled_misses() {
        let lib = Library::in_memory();
        lib.record_miss("老歌", "放一首老歌").unwrap();
        lib.record_miss("新歌", "放一首新歌").unwrap();
        lib.record_miss("忽略的歌", "放一首忽略的歌").unwrap();
        lib.record_miss("还在等", "放一首还在等").unwrap();
        assert_eq!(lib.settle_misses_by(|key| key == "老歌" || key == "新歌"), 2);

        // 把「老歌」的结清时间改到 40 天前
        let old = now_millis() - 40 * 86_400_000;
        lib.conn
            .execute(
                "UPDATE misses SET filled_at = ?1 WHERE key_norm = '老歌'",
                params![old],
            )
            .unwrap();

        let ignored_id = lib
            .misses(Some("pending"))
            .iter()
            .find(|item| item.key == "忽略的歌")
            .map(|item| item.id)
            .unwrap();
        assert!(lib.ignore_miss(ignored_id));

        assert_eq!(lib.prune_misses(30), 1, "只删 30 天前的 filled");
        let left: Vec<String> = lib.misses(None).into_iter().map(|item| item.key).collect();
        assert!(left.contains(&"新歌".to_string()), "新的 filled 要留");
        assert!(left.contains(&"忽略的歌".to_string()), "ignored 不删");
        assert!(left.contains(&"还在等".to_string()), "pending 不删");
        assert!(!left.contains(&"老歌".to_string()));
    }

    #[test]
    fn ignored_miss_is_not_deleted() {
        let lib = Library::in_memory();
        lib.record_miss("不存在的歌", "放一首不存在的歌").unwrap();
        let id = lib.misses(Some("pending"))[0].id;

        assert!(lib.ignore_miss(id));
        assert!(lib.misses(Some("pending")).is_empty());
        // 行还在，只是状态变了
        let all = lib.misses(None);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].state, "ignored");
    }

    #[test]
    fn distance_helper() {
        assert!(within_distance("偏爱", "偏偏", 1));
        assert!(!within_distance("偏爱", "偏偏", 0));
        assert!(within_distance("abc", "abc", 0));
        assert!(!within_distance("晴天", "晴天霹雳", 1));
    }

    #[test]
    fn normalization_strips_brackets_and_separators() {
        assert_eq!(normalize("睡前别想太多 - 李雨霏 (1)"), "睡前别想太多李雨霏");
        assert_eq!(normalize("Song (Live) [Remix]"), "song");
    }
}
