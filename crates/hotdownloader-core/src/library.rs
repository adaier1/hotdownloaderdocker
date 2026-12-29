//! 下载目录音频文件管理。
//!
//! 曲库展示的是磁盘上真实存在的歌曲文件，而不是任务记录，因此这里
//! 直接读写下载目录一级目录中的音频文件：扫描、删除、重命名、写入标签。
//! 供 Tauri 命令、独立服务 HTTP 入口与 MCP 工具共用。

use std::path::{Path, PathBuf};

use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{ItemKey, Tag, TagType};
use serde::{Deserialize, Serialize};

/// 下载落盘后常见的可播放音频扩展名（小写、不含点）。
const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "m4a", "aac", "ogg", "opus", "wav", "wma", "ape",
];

/// 重命名时会被替换为下划线的非法字符。
const ILLEGAL_NAME_CHARS: &[char] = &['\\', '/', ':', '*', '?', '"', '<', '>', '|'];

/// 单个音频文件的元信息，字段与前端 `AudioFileEntry` 契约保持一致。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFileEntry {
    /// 文件名（含扩展名）。
    pub name: String,
    /// 文件绝对路径。
    pub path: String,
    /// 文件字节大小。
    pub size: u64,
    /// 小写扩展名，不含点。
    pub extension: String,
}

/// 修改歌名的结果：改名后的文件条目，以及标题标签是否同步成功。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameResult {
    /// 改名后的文件条目，字段与 `AudioFileEntry` 一致（平铺在 JSON 顶层）。
    #[serde(flatten)]
    pub entry: AudioFileEntry,
    /// 文件名是否真的发生了变化；歌名未变时为 `false`，调用方不应触发扫描。
    pub changed: bool,
    /// 文件已改名但内嵌标题标签未能同步时的警告说明。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// 扫描 `directory` 一级目录，返回按文件名排序的音频文件。
///
/// 目录不存在或不可读时返回错误；单个损坏条目会被跳过，不中断整个列表。
pub fn list_audio_files(directory: &str) -> Result<Vec<AudioFileEntry>, String> {
    let entries = std::fs::read_dir(Path::new(directory))
        .map_err(|error| format!("读取下载目录失败: {error}"))?;

    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else { continue };
        if !metadata.is_file() {
            continue;
        }
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
            continue;
        }
        files.push(AudioFileEntry {
            name: entry.file_name().to_string_lossy().into_owned(),
            path: path.to_string_lossy().into_owned(),
            size: metadata.len(),
            extension,
        });
    }

    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// 单个文件删除失败的信息。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteFailure {
    /// 请求删除的原始路径。
    pub path: String,
    /// 失败原因。
    pub error: String,
}

/// 批量删除结果。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    /// 成功删除的文件数量。
    pub deleted: usize,
    /// 删除失败的条目。
    pub failed: Vec<DeleteFailure>,
}

/// 删除 `directory` 下由 `paths` 指定的音频文件。
///
/// 为防止目录穿越，只取每个路径的文件名并拼接回受信任的下载目录，
/// 因此调用方即使传入任意路径也无法删除目录外的文件。非音频扩展名会被拒绝。
pub fn delete_audio_files(directory: &str, paths: &[String]) -> Result<DeleteResult, String> {
    let dir = Path::new(directory);
    if !dir.is_dir() {
        return Err(format!("下载目录不存在: {directory}"));
    }

    let mut deleted = 0usize;
    let mut failed = Vec::new();
    for raw in paths {
        let Some(name) = Path::new(raw).file_name().and_then(|name| name.to_str()) else {
            failed.push(DeleteFailure {
                path: raw.clone(),
                error: "非法文件名".to_string(),
            });
            continue;
        };
        let target = dir.join(name);
        let extension = target
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
            failed.push(DeleteFailure {
                path: raw.clone(),
                error: "不是可删除的音频文件".to_string(),
            });
            continue;
        }
        match std::fs::remove_file(&target) {
            Ok(()) => deleted += 1,
            Err(error) => failed.push(DeleteFailure {
                path: raw.clone(),
                error: error.to_string(),
            }),
        }
    }

    Ok(DeleteResult { deleted, failed })
}

/// 校验并定位下载目录内的音频文件；只取文件名，防止目录穿越。
fn resolve_audio_file(directory: &str, path: &str) -> Result<PathBuf, String> {
    let dir = Path::new(directory);
    if !dir.is_dir() {
        return Err(format!("下载目录不存在: {directory}"));
    }
    let name = Path::new(path)
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("非法文件路径")?;
    let target = dir.join(name);
    let extension = target
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        return Err("不是可操作的音频文件".to_string());
    }
    if !target.is_file() {
        return Err(format!("文件不存在: {}", target.display()));
    }
    Ok(target)
}

/// 根据磁盘文件构造 `AudioFileEntry`。
fn entry_for(path: &Path) -> Result<AudioFileEntry, String> {
    let metadata =
        std::fs::metadata(path).map_err(|error| format!("读取文件信息失败: {error}"))?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("非法文件名")?
        .to_string();
    Ok(AudioFileEntry {
        name,
        path: path.to_string_lossy().into_owned(),
        size: metadata.len(),
        extension,
    })
}

/// 规范化用户提供的文件名：去掉目录部分、替换非法字符、必要时补上音频扩展名。
fn normalize_file_name(raw: &str, fallback_extension: &str) -> Result<String, String> {
    let name = Path::new(raw)
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("非法文件名")?
        .trim();
    if name.is_empty() {
        return Err("文件名不能为空".to_string());
    }
    let mut cleaned: String = name
        .chars()
        .map(|ch| if ILLEGAL_NAME_CHARS.contains(&ch) { '_' } else { ch })
        .collect();
    let extension = Path::new(&cleaned)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !AUDIO_EXTENSIONS.contains(&extension.as_str()) {
        let base = cleaned.trim_end_matches('.').trim();
        if base.is_empty() {
            return Err("文件名不能为空".to_string());
        }
        cleaned = format!("{base}.{fallback_extension}");
    }
    Ok(cleaned)
}

/// 重命名下载目录内的音频文件，返回新的文件条目。
///
/// `new_name` 只取文件名部分；不含受支持扩展名时会沿用原扩展名。
pub fn rename_audio_file(
    directory: &str,
    path: &str,
    new_name: &str,
) -> Result<AudioFileEntry, String> {
    let old_path = resolve_audio_file(directory, path)?;
    let fallback_extension = old_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("mp3")
        .to_ascii_lowercase();
    let file_name = normalize_file_name(new_name, &fallback_extension)?;
    let new_path = Path::new(directory).join(&file_name);

    if new_path == old_path {
        return entry_for(&old_path);
    }
    if new_path.exists() {
        return Err(format!("目标文件已存在: {file_name}"));
    }
    std::fs::rename(&old_path, &new_path).map_err(|error| format!("重命名失败: {error}"))?;
    entry_for(&new_path)
}

/// 清洗歌名或歌手片段：去除首尾空白，把文件名非法字符和控制字符替换为下划线。
///
/// 歌名、歌手只参与文件名中 ` - ` 分隔的片段，因此必须在拼接文件名前先替换分隔符，
/// 避免 `Path::file_name` 把 `/`、`\` 当作目录分隔而截掉前半段。
fn sanitize_component(raw: &str) -> String {
    raw.trim()
        .chars()
        .map(|ch| {
            if ILLEGAL_NAME_CHARS.contains(&ch) || ch.is_control() {
                '_'
            } else {
                ch
            }
        })
        .collect()
}

/// 修改曲库音频的歌名与歌手：文件名按 `歌名 - 歌手 - 专辑 - 音质` 解析，
/// 替换前两段（歌手未提供时保持原样），其余后缀与扩展名原样保留；
/// 同时把内嵌标题、歌手标签同步为新值。
///
/// `artist`：
/// - `None`：沿用原歌手片段（兼容只改歌名的调用方）；
/// - `Some("")`：删除歌手片段（仅当后面没有专辑/音质等后缀时允许）；
/// - `Some(value)`：替换或新增歌手片段。
///
/// 目标文件已存在时返回错误且不改动任何文件。标签写入失败不影响改名结果，错误会放在
/// `warning` 中返回（例如不支持写入标签的音频格式）。文件名未变化时返回 `changed = false`。
pub fn rename_audio_title(
    directory: &str,
    path: &str,
    title: &str,
    artist: Option<&str>,
) -> Result<RenameResult, String> {
    let old_path = resolve_audio_file(directory, path)?;
    let old_name = old_path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or("非法文件名")?
        .to_string();
    let old_extension = old_path
        .extension()
        .and_then(|value| value.to_str())
        .ok_or("非法文件名")?;

    let cleaned_title = sanitize_component(title);
    if cleaned_title.is_empty() {
        return Err("歌名不能为空".to_string());
    }
    if cleaned_title.contains(" - ") {
        return Err("歌名不能包含 \" - \"（文件名用它分隔歌名与歌手）".to_string());
    }

    // 与曲库页一致：文件名主干按 ` - ` 拆成 歌名 / 歌手 / 专辑 / 音质 等片段。
    let old_base = old_name
        .rsplit_once('.')
        .map(|(base, _)| base)
        .unwrap_or(&old_name);
    let old_segments: Vec<&str> = old_base.split(" - ").collect();
    let old_has_artist = old_segments
        .get(1)
        .is_some_and(|value| !value.trim().is_empty());
    let rest: &[&str] = old_segments.get(2..).unwrap_or(&[]);

    let mut segments: Vec<String> = vec![cleaned_title];
    let new_artist = match artist {
        None => {
            // 未提供歌手时保留原文件名后缀（包括原有歌手片段与空格）。
            if old_segments.len() > 1 {
                segments.extend(old_segments[1..].iter().map(|part| (*part).to_string()));
            }
            None
        }
        Some(raw) => {
            let cleaned_artist = sanitize_component(raw);
            if cleaned_artist.contains(" - ") {
                return Err("歌手不能包含 \" - \"（文件名用它分隔歌名与歌手）".to_string());
            }
            if cleaned_artist.is_empty() {
                if !rest.is_empty() {
                    return Err(
                        "歌手不能为空：文件名中还有专辑或音质等后缀，清空歌手会让后缀错位"
                            .to_string(),
                    );
                }
                None
            } else {
                segments.push(cleaned_artist.clone());
                segments.extend(rest.iter().map(|part| (*part).to_string()));
                Some(cleaned_artist)
            }
        }
    };
    let candidate = format!("{}.{old_extension}", segments.join(" - "));

    let entry = rename_audio_file(directory, path, &candidate)?;
    if entry.name == old_name {
        return Ok(RenameResult {
            entry,
            changed: false,
            warning: None,
        });
    }

    // 用清洗、规范化后的文件名反推最终歌名与歌手，保证标签和曲库显示一致。
    let final_base = entry
        .name
        .rsplit_once('.')
        .map(|(base, _)| base)
        .unwrap_or(&entry.name);
    let final_segments: Vec<&str> = final_base.split(" - ").collect();
    let final_title = final_segments
        .first()
        .copied()
        .unwrap_or(final_base)
        .trim()
        .to_string();
    let final_artist = final_segments
        .get(1)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    // 只改歌名（artist = None）时不碰歌手标签；显式传入歌手时同步写入或清除。
    let artist_tag = if artist.is_some() && (new_artist.is_some() || old_has_artist) {
        Some(final_artist.clone().unwrap_or_default())
    } else {
        None
    };
    let warning = match write_audio_metadata(
        directory,
        &entry.path,
        &MetadataUpdate {
            title: Some(final_title),
            artist: artist_tag,
            ..Default::default()
        },
    ) {
        Ok(()) => None,
        Err(error) => {
            log::warn!("重命名后同步标题标签失败（{}）：{error}", entry.path);
            Some(format!("已改名，但写入歌名/歌手标签失败：{error}"))
        }
    };
    // 写入标题标签会改变文件大小，重新读取条目让返回值与磁盘一致。
    let entry = entry_for(Path::new(&entry.path))?;
    Ok(RenameResult {
        entry,
        changed: true,
        warning,
    })
}

/// 音频标签修改请求：仅提供的字段会被写入，空字符串表示清除该字段，
/// 未提供的字段保持不变。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataUpdate {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub lyrics: Option<String>,
}

/// 写入/修改下载目录内音频文件的标签（标题、歌手、专辑、歌词）。
pub fn write_audio_metadata(
    directory: &str,
    path: &str,
    update: &MetadataUpdate,
) -> Result<(), String> {
    if update.title.is_none()
        && update.artist.is_none()
        && update.album.is_none()
        && update.lyrics.is_none()
    {
        return Err("没有需要修改的标签字段".to_string());
    }
    let target = resolve_audio_file(directory, path)?;

    let mut tagged_file =
        lofty::read_from_path(&target).map_err(|error| format!("读取音频文件失败: {error}"))?;
    // 与下载收尾保持一致：移除 128 字节的旧 ID3v1，避免多字节字符截断。
    if tagged_file.remove(TagType::Id3v1).is_some() {
        log::info!("已移除 ID3v1 标签，避免多字节字符截断引发崩溃");
    }
    let tag_type = tagged_file.primary_tag_type();
    if tagged_file.primary_tag().is_none() {
        tagged_file.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged_file
        .primary_tag_mut()
        .ok_or_else(|| "无法获取音频标签".to_string())?;

    for (key, value) in [
        (ItemKey::TrackTitle, update.title.as_ref()),
        (ItemKey::TrackArtist, update.artist.as_ref()),
        (ItemKey::AlbumTitle, update.album.as_ref()),
        (ItemKey::Lyrics, update.lyrics.as_ref()),
    ] {
        let Some(value) = value else { continue };
        tag.remove_key(&key);
        if !value.is_empty() {
            tag.insert_text(key, value.clone());
        }
    }

    tagged_file
        .save_to_path(&target, WriteOptions::default())
        .map_err(|error| format!("保存标签失败: {error}"))?;
    log::info!("音频标签已写入: {}", target.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE_MP3: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hotdownloader-server/testdata/audio/silence.mp3"
    ));

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hotdownloader-library-{:x}",
            rand::random::<u64>()
        ));
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|error| panic!("创建临时目录失败 {}: {error}", dir.display()));
        dir
    }

    fn write_fixture(dir: &Path, name: &str, title: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, FIXTURE_MP3).unwrap();
        write_audio_metadata(
            dir.to_str().unwrap(),
            path.to_str().unwrap(),
            &MetadataUpdate {
                title: Some(title.to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        path
    }

    fn tag_title(path: &Path) -> Option<String> {
        let file = lofty::read_from_path(path).unwrap();
        file.primary_tag()?
            .get_string(&ItemKey::TrackTitle)
            .map(str::to_string)
    }

    fn tag_artist(path: &Path) -> Option<String> {
        let file = lofty::read_from_path(path).unwrap();
        file.primary_tag()?
            .get_string(&ItemKey::TrackArtist)
            .map(str::to_string)
    }

    #[test]
    fn rename_title_keeps_suffix_and_updates_tag() {
        let dir = temp_dir();
        let old = write_fixture(&dir, "旧歌名 - 周杰伦 - 叶惠美 - 320kmp3.mp3", "旧歌名");
        let result = rename_audio_title(
            dir.to_str().unwrap(),
            old.to_str().unwrap(),
            " 晴天 ",
            None,
        )
        .unwrap();

        assert!(result.changed);
        assert!(result.warning.is_none(), "意外的警告: {:?}", result.warning);
        assert_eq!(result.entry.name, "晴天 - 周杰伦 - 叶惠美 - 320kmp3.mp3");
        assert_eq!(result.entry.extension, "mp3");
        assert!(!old.exists());
        let new_path = dir.join(&result.entry.name);
        assert!(new_path.is_file());
        assert_eq!(
            result.entry.size,
            std::fs::metadata(&new_path).unwrap().len()
        );
        assert_eq!(tag_title(&new_path).as_deref(), Some("晴天"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_title_without_suffix_keeps_extension_case() {
        let dir = temp_dir();
        let old = write_fixture(&dir, "旧歌名.MP3", "旧歌名");
        let result = rename_audio_title(
            dir.to_str().unwrap(),
            old.to_str().unwrap(),
            "新歌名",
            None,
        )
        .unwrap();

        assert!(result.changed);
        assert_eq!(result.entry.name, "新歌名.MP3");
        assert_eq!(tag_title(&dir.join("新歌名.MP3")).as_deref(), Some("新歌名"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_title_sanitizes_illegal_characters() {
        let dir = temp_dir();
        let old = write_fixture(&dir, "旧歌名 - 歌手 - 专辑.mp3", "旧歌名");
        let result = rename_audio_title(
            dir.to_str().unwrap(),
            old.to_str().unwrap(),
            "A/B\\C:D*E?F\"G<H>I|J",
            None,
        )
        .unwrap();

        assert!(result.changed);
        assert_eq!(result.entry.name, "A_B_C_D_E_F_G_H_I_J - 歌手 - 专辑.mp3");
        assert_eq!(
            tag_title(&dir.join(&result.entry.name)).as_deref(),
            Some("A_B_C_D_E_F_G_H_I_J")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_title_rejects_invalid_names_and_existing_targets() {
        let dir = temp_dir();
        let old = write_fixture(&dir, "旧歌名 - 歌手.mp3", "旧歌名");
        let existing = write_fixture(&dir, "已存在 - 歌手.mp3", "已存在");
        let directory = dir.to_str().unwrap();
        let old_str = old.to_str().unwrap();

        assert!(rename_audio_title(directory, old_str, "   ", None)
            .unwrap_err()
            .contains("不能为空"));
        assert!(rename_audio_title(directory, old_str, "A - B", None)
            .unwrap_err()
            .contains("分隔"));
        assert!(rename_audio_title(directory, old_str, "已存在", None)
            .unwrap_err()
            .contains("目标文件已存在"));
        assert!(old.exists() && existing.exists());
        assert_eq!(tag_title(&old).as_deref(), Some("旧歌名"));
        assert_eq!(tag_title(&existing).as_deref(), Some("已存在"));

        // 歌名未变化时是空操作：不写标签，也不报告 changed。
        let unchanged = rename_audio_title(directory, old_str, "旧歌名", Some("歌手")).unwrap();
        assert!(!unchanged.changed);
        assert_eq!(unchanged.entry.name, "旧歌名 - 歌手.mp3");
        assert!(old.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_title_returns_warning_when_tag_cannot_be_written() {
        let dir = temp_dir();
        let old = dir.join("旧歌名 - 歌手.wma");
        std::fs::write(&old, b"not a real wma file").unwrap();
        let result = rename_audio_title(
            dir.to_str().unwrap(),
            old.to_str().unwrap(),
            "新歌名",
            None,
        )
        .unwrap();

        assert!(result.changed);
        assert_eq!(result.entry.name, "新歌名 - 歌手.wma");
        assert!(result.warning.as_deref().unwrap_or("").contains("标签"));
        assert!(!old.exists());
        assert!(dir.join("新歌名 - 歌手.wma").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_title_and_artist_updates_both_segments_and_tags() {
        let dir = temp_dir();
        let old = write_fixture(
            &dir,
            "旧歌名 - 旧歌手 - 叶惠美 - 320kmp3.mp3",
            "旧歌名",
        );
        // 先写入旧歌手标签，确认会被新歌手覆盖。
        write_audio_metadata(
            dir.to_str().unwrap(),
            old.to_str().unwrap(),
            &MetadataUpdate {
                artist: Some("旧歌手".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let result = rename_audio_title(
            dir.to_str().unwrap(),
            old.to_str().unwrap(),
            " 晴天 ",
            Some(" 周杰伦 "),
        )
        .unwrap();

        assert!(result.changed);
        assert!(result.warning.is_none(), "意外的警告: {:?}", result.warning);
        assert_eq!(
            result.entry.name,
            "晴天 - 周杰伦 - 叶惠美 - 320kmp3.mp3"
        );
        let new_path = dir.join(&result.entry.name);
        assert_eq!(tag_title(&new_path).as_deref(), Some("晴天"));
        assert_eq!(tag_artist(&new_path).as_deref(), Some("周杰伦"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_can_add_or_remove_artist_segment() {
        let dir = temp_dir();
        let directory = dir.to_str().unwrap();

        // 原本只有歌名的文件可以补上歌手。
        let old = write_fixture(&dir, "旧歌名.MP3", "旧歌名");
        let result =
            rename_audio_title(directory, old.to_str().unwrap(), "晴天", Some("周杰伦")).unwrap();
        assert_eq!(result.entry.name, "晴天 - 周杰伦.MP3");
        assert_eq!(
            tag_artist(&dir.join("晴天 - 周杰伦.MP3")).as_deref(),
            Some("周杰伦")
        );

        // 没有专辑/音质后缀时，清空歌手会回到只有歌名的文件名并清除歌手标签。
        let path = dir.join("晴天 - 周杰伦.MP3");
        let result = rename_audio_title(
            directory,
            path.to_str().unwrap(),
            "晴天",
            Some("   "),
        )
        .unwrap();
        assert!(result.changed);
        assert_eq!(result.entry.name, "晴天.MP3");
        assert_eq!(tag_artist(&dir.join("晴天.MP3")), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_rejects_clearing_artist_when_later_suffixes_exist() {
        let dir = temp_dir();
        let old = write_fixture(&dir, "旧歌名 - 旧歌手 - 专辑.mp3", "旧歌名");
        let directory = dir.to_str().unwrap();
        let old_str = old.to_str().unwrap();

        let error = rename_audio_title(directory, old_str, "新歌名", Some("  "))
            .unwrap_err();
        assert!(error.contains("歌手不能为空"));
        assert!(old.exists());
        assert_eq!(
            tag_title(&old).as_deref(),
            Some("旧歌名")
        );
        assert_eq!(tag_artist(&old), None);

        let error = rename_audio_title(directory, old_str, "新歌名", Some("A - B"))
            .unwrap_err();
        assert!(error.contains("歌手不能包含"));
        assert!(old.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rename_sanitizes_artist_and_keeps_legacy_callers_artist() {
        let dir = temp_dir();
        let old = write_fixture(&dir, "旧歌名 - 旧歌手 - 专辑.mp3", "旧歌名");
        let directory = dir.to_str().unwrap();
        let result = rename_audio_title(
            directory,
            old.to_str().unwrap(),
            "新歌名",
            Some("A/B:C*D"),
        )
        .unwrap();
        assert_eq!(result.entry.name, "新歌名 - A_B_C_D - 专辑.mp3");
        assert_eq!(
            tag_artist(&dir.join(&result.entry.name)).as_deref(),
            Some("A_B_C_D")
        );

        // 不传 artist 时保持原歌手片段与标签，不会把歌手标签清掉。
        let old2 = write_fixture(&dir, "旧歌名 - 原歌手 - 专辑.mp3", "旧歌名");
        write_audio_metadata(
            directory,
            old2.to_str().unwrap(),
            &MetadataUpdate {
                artist: Some("原歌手".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        let result = rename_audio_title(directory, old2.to_str().unwrap(), "只改歌名", None).unwrap();
        assert_eq!(result.entry.name, "只改歌名 - 原歌手 - 专辑.mp3");
        let path = dir.join(&result.entry.name);
        assert_eq!(tag_title(&path).as_deref(), Some("只改歌名"));
        assert_eq!(tag_artist(&path).as_deref(), Some("原歌手"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
