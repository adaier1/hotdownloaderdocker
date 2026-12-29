use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// 支持的音乐平台标识；具体 API 实现由运行时的 worker 提供。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    /// QQ 音乐
    #[serde(rename = "qqmusic")]
    QqMusic,
    /// 酷我音乐
    #[serde(rename = "kuwo")]
    Kuwo,
    /// 酷狗音乐
    #[serde(rename = "kugou")]
    Kugou,
    /// 网易云音乐
    #[serde(rename = "netease")]
    Netease,
    /// 哔哩哔哩（仅支持视频链接解析，不参与搜索）
    #[serde(rename = "bilibili")]
    Bilibili,
    /// 抖音（仅从分享链接提取视频音频）
    #[serde(rename = "douyin")]
    Douyin,
    /// 快手（仅从分享链接提取视频音频）
    #[serde(rename = "kuaishou")]
    Kuaishou,
    /// 小红书（仅从分享链接提取视频音频）
    #[serde(rename = "redbook")]
    Redbook,
    /// 微博（仅从分享链接提取视频音频）
    #[serde(rename = "weibo")]
    Weibo,
    /// 西瓜视频（仅从分享链接提取视频音频）
    #[serde(rename = "xigua")]
    Xigua,
    /// 汽水音乐（匿名接口；会员曲目只能拿到试听片段）
    #[serde(rename = "qishui")]
    Qishui,
}

impl Platform {
    /// 与前端、持久化记录一致的平台标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::QqMusic => "qqmusic",
            Self::Kuwo => "kuwo",
            Self::Kugou => "kugou",
            Self::Netease => "netease",
            Self::Bilibili => "bilibili",
            Self::Douyin => "douyin",
            Self::Kuaishou => "kuaishou",
            Self::Redbook => "redbook",
            Self::Weibo => "weibo",
            Self::Xigua => "xigua",
            Self::Qishui => "qishui",
        }
    }

    /// 是否为「只解析视频中的音频」的短视频平台。
    pub fn is_video_audio(self) -> bool {
        matches!(
            self,
            Self::Bilibili
                | Self::Douyin
                | Self::Kuaishou
                | Self::Redbook
                | Self::Weibo
                | Self::Xigua
        )
    }
}

impl FromStr for Platform {
    type Err = String;

    /// 从前端或持久化记录中的平台字符串解析。
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "qqmusic" => Ok(Self::QqMusic),
            "kuwo" => Ok(Self::Kuwo),
            "kugou" => Ok(Self::Kugou),
            "netease" => Ok(Self::Netease),
            "bilibili" => Ok(Self::Bilibili),
            "douyin" => Ok(Self::Douyin),
            "kuaishou" => Ok(Self::Kuaishou),
            "redbook" => Ok(Self::Redbook),
            "weibo" => Ok(Self::Weibo),
            "xigua" => Ok(Self::Xigua),
            "qishui" => Ok(Self::Qishui),
            _ => Err(format!("不支持的平台: {value}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Platform;

    #[test]
    fn platform_strings_keep_existing_error_contract() {
        assert_eq!("qqmusic".parse::<Platform>().unwrap(), Platform::QqMusic);
        assert_eq!("kuwo".parse::<Platform>().unwrap(), Platform::Kuwo);
        assert_eq!("kugou".parse::<Platform>().unwrap(), Platform::Kugou);
        assert_eq!("netease".parse::<Platform>().unwrap(), Platform::Netease);
        assert_eq!("qishui".parse::<Platform>().unwrap(), Platform::Qishui);
        assert_eq!(Platform::Qishui.as_str(), "qishui");
        assert_eq!("douyin".parse::<Platform>().unwrap(), Platform::Douyin);
        assert_eq!("kuaishou".parse::<Platform>().unwrap(), Platform::Kuaishou);
        assert_eq!("redbook".parse::<Platform>().unwrap(), Platform::Redbook);
        assert_eq!("weibo".parse::<Platform>().unwrap(), Platform::Weibo);
        assert_eq!("xigua".parse::<Platform>().unwrap(), Platform::Xigua);
        assert!(Platform::Douyin.is_video_audio());
        assert!(!Platform::QqMusic.is_video_audio());
        assert_eq!(
            "other".parse::<Platform>().unwrap_err(),
            "不支持的平台: other"
        );
    }
}
