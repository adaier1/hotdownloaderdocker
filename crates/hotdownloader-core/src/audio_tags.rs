//! 读取本地音频的标题、歌手与专辑，供上传文件按命名模板重命名。
//!
//! 加密容器（`.ncm`、`.mgg` 等）和无法识别的文件读不到标签，返回空值，
//! 调用方据此退回原文件名。

use std::path::Path;

use lofty::file::TaggedFileExt;
use lofty::tag::Accessor;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AudioTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

impl AudioTags {
    /// 没有标题就无法套用歌曲命名模板。
    pub fn is_usable(&self) -> bool {
        self.title.as_deref().is_some_and(|value| !value.trim().is_empty())
    }
}

pub fn read_audio_tags(path: &Path) -> AudioTags {
    let Ok(tagged) = lofty::read_from_path(path) else {
        return AudioTags::default();
    };
    let tag = tagged
        .primary_tag()
        .or_else(|| tagged.first_tag());
    let Some(tag) = tag else {
        return AudioTags::default();
    };
    let clean = |value: Option<std::borrow::Cow<'_, str>>| {
        value
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    AudioTags {
        title: clean(tag.title()),
        artist: clean(tag.artist()),
        album: clean(tag.album()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_tags_require_a_title() {
        assert!(!AudioTags::default().is_usable());
        assert!(!AudioTags {
            title: Some("  ".into()),
            ..Default::default()
        }
        .is_usable());
    }

    #[test]
    fn missing_file_yields_empty_tags() {
        let path = std::env::temp_dir().join("hotdownloader-missing-file.flac");
        assert_eq!(read_audio_tags(&path), AudioTags::default());
    }
}
