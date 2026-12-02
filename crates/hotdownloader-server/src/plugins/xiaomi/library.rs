//! 曲库索引：把歌曲元信息落进 SQLite，点歌时不再依赖文件名。
//!
//! 三件事：
//! 1. 扫描下载目录，读标签（title / artist / album）写入 `songs`，用 `(size, mtime)`
//!    判断要不要重读——没变的文件直接跳过，几千首也不至于每次启动都解一遍。
//! 2. 文件消失时标 `missing=1` 而不是删行，历史记录还要引用。
//! 3. 按关键词分级匹配：精确 → 标签 → 包含 → 编辑距离。
//!
//! 对外只暴露 [`Library::search`]，存储换成别的东西时调用方不用改。

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{params, Connection, OptionalExtension};

/// 匹配到的一首歌。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub id: i64,
    pub path: PathBuf,
    pub name: String,
    pub title: String,
    pub artist: String,
    /// 命中方式，用于日志与排查。
    pub reason: &'static str,
}

/// 曲库索引。
pub struct Library {
    conn: Connection,
}

impl Library {
    /// 打开（必要时创建）索引库。
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("建目录失败: {error}"))?;
        }
        let conn = Connection::open(path).map_err(|error| format!("打开曲库失败: {error}"))?;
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

    /// 顺序迁移：以后加字段只往后追加，不改已有步骤。
    fn migrate(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE IF NOT EXISTS songs (
                     id          INTEGER PRIMARY KEY,
                     path        TEXT NOT NULL UNIQUE,
                     name        TEXT NOT NULL,
                     size        INTEGER NOT NULL,
                     mtime       INTEGER NOT NULL,
                     title       TEXT NOT NULL DEFAULT '',
                     artist      TEXT NOT NULL DEFAULT '',
                     album       TEXT NOT NULL DEFAULT '',
                     duration_ms INTEGER NOT NULL DEFAULT 0,
                     missing     INTEGER NOT NULL DEFAULT 0,
                     scanned_at  INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE INDEX IF NOT EXISTS idx_songs_missing ON songs(missing);
                 -- 缺歌台账：按归一化歌名聚合，补上后改状态而不是删行。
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

    /// 扫描目录，把新增/变更的文件写入索引，缺失的标记出来。
    ///
    /// 返回 (新增或更新数, 标记缺失数)。
    pub fn sync(&self, directory: &Path) -> Result<(usize, usize), String> {
        let entries = std::fs::read_dir(directory).map_err(|error| format!("读取目录失败: {error}"))?;
        let mut seen: Vec<String> = Vec::new();
        let mut touched = 0usize;

        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else { continue };
            if !metadata.is_file() || !is_audio(&path) {
                continue;
            }
            let key = path.to_string_lossy().into_owned();
            seen.push(key.clone());
            let size = metadata.len() as i64;
            let mtime = mtime_of(&metadata);

            // 没变就不重读标签。
            let existing: Option<(i64, i64, i64)> = self
                .conn
                .query_row(
                    "SELECT id, size, mtime FROM songs WHERE path = ?1",
                    params![key],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(|error| format!("查询曲库失败: {error}"))?;
            if let Some((id, old_size, old_mtime)) = existing {
                if old_size == size && old_mtime == mtime {
                    // 之前标过缺失，现在又回来了。
                    let _ = self.conn.execute(
                        "UPDATE songs SET missing = 0 WHERE id = ?1 AND missing = 1",
                        params![id],
                    );
                    continue;
                }
            }

            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (title, artist, album, duration_ms) = read_tags(&path);
            self.conn
                .execute(
                    "INSERT INTO songs (path, name, size, mtime, title, artist, album, duration_ms,
                                        missing, scanned_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9)
                     ON CONFLICT(path) DO UPDATE SET
                        name = excluded.name, size = excluded.size, mtime = excluded.mtime,
                        title = excluded.title, artist = excluded.artist, album = excluded.album,
                        duration_ms = excluded.duration_ms, missing = 0,
                        scanned_at = excluded.scanned_at",
                    params![
                        key,
                        name,
                        size,
                        mtime,
                        title,
                        artist,
                        album,
                        duration_ms,
                        now_millis()
                    ],
                )
                .map_err(|error| format!("写入曲库失败: {error}"))?;
            touched += 1;
        }

        // 目录里没见到的，标缺失。
        let mut missed = 0usize;
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM songs WHERE missing = 0")
            .map_err(|error| format!("查询曲库失败: {error}"))?;
        let rows: Vec<(i64, String)> = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|error| format!("查询曲库失败: {error}"))?
            .flatten()
            .collect();
        for (id, path) in rows {
            if !seen.contains(&path) {
                let _ = self
                    .conn
                    .execute("UPDATE songs SET missing = 1 WHERE id = ?1", params![id]);
                missed += 1;
            }
        }
        Ok((touched, missed))
    }

    /// 曲库里有多少首可用的歌。
    pub fn count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM songs WHERE missing = 0", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_or(0) as usize
    }

    /// 按关键词找一首歌。空关键词表示随机取一首。
    ///
    /// 分级：精确归一化名 → 标签 title → 标签 artist → 包含 → 编辑距离 ≤1。
    pub fn search(&self, keyword: &str) -> Option<Song> {
        let needle = normalize(keyword);
        let rows = self.all()?;
        if rows.is_empty() {
            return None;
        }
        if needle.is_empty() {
            let first = &rows[0];
            return Some(Song {
                id: first.id,
                path: PathBuf::from(&first.path),
                name: first.name.clone(),
                title: first.title.clone(),
                artist: first.artist.clone(),
                reason: "随机",
            });
        }

        // 1. 文件名（去扩展名）或标签完全等于关键词
        if let Some(row) = rows.iter().find(|row| {
            normalize(stem(&row.name)) == needle
                || normalize(&row.title) == needle
                || normalize(&format!("{} - {}", row.title, row.artist)) == needle
        }) {
            return Some(row.to_song("精确"));
        }
        // 2. 歌手完全等于关键词（「周杰伦的歌」）
        if let Some(row) = rows
            .iter()
            .find(|row| !row.artist.is_empty() && normalize(&row.artist) == needle)
        {
            return Some(row.to_song("歌手"));
        }
        // 3. 包含
        if let Some(row) = rows.iter().find(|row| {
            let haystack = normalize(&format!(
                "{} {} {} {}",
                stem(&row.name),
                row.title,
                row.artist,
                row.album
            ));
            haystack.contains(&needle)
        }) {
            return Some(row.to_song("包含"));
        }
        // 4. 容忍听错一两个字
        if needle.len() >= 2 {
            if let Some(row) = rows.iter().find(|row| {
                let name = normalize(stem(&row.name));
                within_distance(&name, &needle, 1)
                    || (!row.title.is_empty() && within_distance(&normalize(&row.title), &needle, 1))
            }) {
                return Some(row.to_song("近似"));
            }
        }
        None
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

    /// 把已经能放到的缺歌标成已补上。返回本次结清的条数。
    pub fn settle_misses(&self) -> usize {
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
            if let Some(song) = self.search(&key) {
                let _ = self.conn.execute(
                    "UPDATE misses SET state = 'filled', song_id = ?2, filled_at = ?3 WHERE id = ?1",
                    params![id, song.id, now_millis()],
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

    fn all(&self) -> Option<Vec<Row>> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, path, name, title, artist, album FROM songs
                 WHERE missing = 0 ORDER BY name",
            )
            .ok()?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Row {
                    id: row.get(0)?,
                    path: row.get(1)?,
                    name: row.get(2)?,
                    title: row.get(3)?,
                    artist: row.get(4)?,
                    album: row.get(5)?,
                })
            })
            .ok()?
            .flatten()
            .collect();
        Some(rows)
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

struct Row {
    id: i64,
    path: String,
    name: String,
    title: String,
    artist: String,
    album: String,
}

impl Row {
    fn to_song(&self, reason: &'static str) -> Song {
        Song {
            id: self.id,
            path: PathBuf::from(&self.path),
            name: self.name.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            reason,
        }
    }
}

/// 读标签；读不到就用文件名兜底。
fn read_tags(path: &Path) -> (String, String, String, i64) {
    use lofty::file::TaggedFileExt;
    use lofty::prelude::{Accessor, AudioFile};

    let Ok(tagged) = lofty::read_from_path(path) else {
        return (String::new(), String::new(), String::new(), 0);
    };
    let duration = tagged.properties().duration().as_millis() as i64;
    let Some(tag) = tagged.primary_tag().or_else(|| tagged.first_tag()) else {
        return (String::new(), String::new(), String::new(), duration);
    };
    (
        tag.title().map(|value| value.to_string()).unwrap_or_default(),
        tag.artist().map(|value| value.to_string()).unwrap_or_default(),
        tag.album().map(|value| value.to_string()).unwrap_or_default(),
        duration,
    )
}

fn is_audio(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "mp3" | "flac" | "m4a" | "aac" | "ogg" | "opus" | "wav" | "wma" | "ape"
    )
}

fn mtime_of(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_millis() as i64)
        .unwrap_or(0)
}

/// 去掉扩展名。
fn stem(name: &str) -> &str {
    name.rsplit_once('.').map(|(head, _)| head).unwrap_or(name)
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

    fn seed(library: &Library, rows: &[(&str, &str, &str)]) {
        for (name, title, artist) in rows {
            library
                .conn
                .execute(
                    "INSERT INTO songs (path, name, size, mtime, title, artist, album, duration_ms,
                                        missing, scanned_at)
                     VALUES (?1, ?2, 1, 1, ?3, ?4, '', 0, 0, 0)",
                    params![format!("/music/{name}"), name, title, artist],
                )
                .unwrap();
        }
    }

    fn library() -> Library {
        let library = Library::in_memory();
        seed(
            &library,
            &[
                ("晴天 - 周杰伦.flac", "晴天", "周杰伦"),
                ("偏爱 - 张芸京.m4a", "偏爱", "张芸京"),
                ("海阔天空 - BEYOND.flac", "海阔天空", "BEYOND"),
                ("睡前别想太多 - 李雨霏 (1).m4a", "睡前别想太多", "李雨霏"),
            ],
        );
        library
    }

    #[test]
    fn finds_by_file_name_and_tag() {
        let lib = library();
        assert_eq!(lib.search("偏爱").unwrap().name, "偏爱 - 张芸京.m4a");
        // 关键词是口令解析后的歌名，不带头部的「放一首」。
        assert_eq!(lib.search("晴天").unwrap().name, "晴天 - 周杰伦.flac");
    }

    #[test]
    fn artist_only_returns_that_artist() {
        let lib = library();
        let song = lib.search("周杰伦").unwrap();
        assert_eq!(song.reason, "歌手");
        assert_eq!(song.artist, "周杰伦");
    }

    #[test]
    fn tolerates_one_wrong_character() {
        let lib = library();
        // 听成「偏偏」
        let song = lib.search("偏偏").unwrap();
        assert_eq!(song.name, "偏爱 - 张芸京.m4a");
        assert_eq!(song.reason, "近似");
    }

    #[test]
    fn ignores_version_suffixes() {
        let lib = library();
        assert_eq!(lib.search("睡前别想太多").unwrap().reason, "精确");
        assert_eq!(lib.search("海阔天空").unwrap().reason, "精确");
    }

    #[test]
    fn empty_keyword_is_random() {
        let lib = library();
        assert_eq!(lib.search("").unwrap().reason, "随机");
    }

    #[test]
    fn unknown_song_returns_none() {
        let lib = library();
        assert!(lib.search("不存在的歌曲名").is_none());
    }

    #[test]
    fn miss_ledger_aggregates_and_settles() {
        let lib = library();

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
        assert_eq!(lib.settle_misses(), 0);

        // 补进曲库后，下次结账自动标 filled
        seed(&lib, &[("成都 - 赵雷.flac", "成都", "赵雷")]);
        assert_eq!(lib.settle_misses(), 1);
        assert!(lib.misses(Some("pending")).is_empty());
        let filled = lib.misses(Some("filled"));
        assert_eq!(filled.len(), 1);
        assert!(filled[0].filled_at.is_some());
    }

    #[test]
    fn prunes_only_old_filled_misses() {
        let lib = library();
        // 一条老的已补上、一条新的已补上、一条忽略、一条待处理
        lib.record_miss("老歌", "放一首老歌").unwrap();
        lib.record_miss("新歌", "放一首新歌").unwrap();
        lib.record_miss("忽略的歌", "放一首忽略的歌").unwrap();
        lib.record_miss("还在等", "放一首还在等").unwrap();
        seed(
            &lib,
            &[
                ("老歌.flac", "老歌", "老王"),
                ("新歌.flac", "新歌", "小李"),
            ],
        );
        assert_eq!(lib.settle_misses(), 2);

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
        let lib = library();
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
