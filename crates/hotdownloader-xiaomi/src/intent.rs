//! 口令识别：把「放一首成都」这类识别文本变成结构化意图。
//!
//! 纯规则、可单测：每个判断都能在点歌记录里解释清楚，不确定是不是点歌的一律交回小爱。
//! 规则来源参考 TrackFerry 的 `internal/intent`（Apache-2.0），按本项目的字段做了删减：
//! 只保留点歌、控制、随机三类，收藏 / 歌单 / 换版本等留待以后。

use serde::Serialize;
use unicode_segmentation_free::normalize;

/// 意图种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// 具体某首歌，可能带歌手。
    Song,
    /// 某个歌手的歌。
    Artist,
    /// 「随便放点音乐」。
    Random,
    /// 指定飞牛音乐里的一个歌单（`title` 是歌单关键词，可为空表示随机）。
    Playlist,
    /// 暂停 / 继续 / 下一首 / 停止。
    Control,
    /// 不是点歌，交回小爱。
    None,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Intent {
    pub kind: Kind,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub artist: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub control: String,
}

impl Intent {
    /// 是否是我们该接的口令。
    pub fn music(&self) -> bool {
        self.kind != Kind::None
    }

    /// 页面上显示的一句话，例如「播放 · 成都」。
    pub fn label(&self) -> String {
        match self.kind {
            Kind::Song => {
                if self.artist.is_empty() {
                    format!("点歌 · {}", self.title)
                } else {
                    format!("点歌 · {} - {}", self.artist, self.title)
                }
            }
            Kind::Artist => format!("歌手 · {}", self.artist),
            Kind::Random => "随机播放".into(),
            Kind::Playlist => {
                if self.title.is_empty() {
                    "歌单 · 随机".into()
                } else {
                    format!("歌单 · {}", self.title)
                }
            }
            Kind::Control => format!("控制 · {}", control_label(&self.control)),
            Kind::None => String::new(),
        }
    }

    /// 该口令要拿什么关键词去曲库找歌；`Some("")` 表示随机。
    ///
    /// 控制类（暂停 / 下一首 / 停止）不在这里处理：曾经因为关键词为空被当成随机播放，
    /// 说一句「暂停」反而放起歌来。
    pub fn play_keyword(&self) -> Option<String> {
        match self.kind {
            Kind::Song => Some(if self.title.is_empty() {
                self.artist.clone()
            } else {
                self.title.clone()
            }),
            Kind::Artist => Some(self.artist.clone()),
            Kind::Random => Some(String::new()),
            Kind::Playlist | Kind::Control | Kind::None => None,
        }
    }

    /// 歌单点播：返回歌单关键词（空串表示随机挑一个歌单）。
    pub fn playlist_keyword(&self) -> Option<&str> {
        if self.kind == Kind::Playlist {
            Some(self.title.as_str())
        } else {
            None
        }
    }
}

fn control_label(control: &str) -> &str {
    match control {
        "pause" => "暂停",
        "resume" => "继续",
        "next" => "下一首",
        "previous" => "上一首",
        "stop" => "停止",
        other => other,
    }
}

/// 解析一句识别文本。
pub fn parse(query: &str) -> Intent {
    let text = normalize(query);
    if text.is_empty() {
        return none();
    }
    if let Some(control) = control_of(&text) {
        return Intent {
            kind: Kind::Control,
            title: String::new(),
            artist: String::new(),
            control: control.to_string(),
        };
    }

    // 没有请求动词时，只认「X 的歌」「X 唱的 Y」这类强信号；
    // 其余句子（打开空调、今天天气）一律交回小爱。
    let Some(rest) = strip_verb(&text) else {
        return verb_less(&text);
    };
    // 「放新闻」「播故事」这类不是音乐。
    if NON_MUSIC.iter().any(|word| rest.contains(word)) {
        return none();
    }
    // 「放来点古风歌单」「播放古风的歌单」：先认歌单，避免被后面「歌手 / 歌名」规则抢走。
    if let Some(intent) = playlist_intent(&rest) {
        return intent;
    }
    let body = trim_affixes(&rest);
    let random = Intent {
        kind: Kind::Random,
        title: String::new(),
        artist: String::new(),
        control: String::new(),
    };
    // 「随机播放」：动词本身就是泛指，剩空串也是随机。
    if body.is_empty() {
        return if RANDOM_VERBS.iter().any(|verb| text.starts_with(verb)) {
            random
        } else {
            none()
        };
    }
    // 「播放一下这首歌」：指代上一首，暂时交给小爱。
    if FOLLOW_UPS.contains(&body.as_str()) {
        return none();
    }
    if GENERIC.contains(&body.as_str()) {
        return random;
    }
    // 「周杰伦的歌」：只要歌手。
    for suffix in ["的歌曲", "的歌", "的音乐", "的专辑", "唱的歌"] {
        if let Some(artist) = body.strip_suffix(suffix).map(str::trim) {
            if !artist.is_empty() {
                return Intent {
                    kind: Kind::Artist,
                    title: String::new(),
                    artist: artist.to_string(),
                    control: String::new(),
                };
            }
        }
    }
    // 「周杰伦唱的晴天」「周杰伦的晴天」。
    for separator in ["唱的", "的"] {
        if let Some(index) = body.rfind(separator) {
            if index > 0 && index + separator.len() < body.len() {
                let artist = body[..index].trim();
                let title = body[index + separator.len()..].trim();
                if !artist.is_empty() && !title.is_empty() && !artist.contains('的') {
                    return Intent {
                        kind: Kind::Song,
                        title: title.to_string(),
                        artist: artist.to_string(),
                        control: String::new(),
                    };
                }
            }
        }
    }
    // 「晴天 周杰伦」顺序不确定，整体当歌名，交给检索去匹配。
    Intent {
        kind: Kind::Song,
        title: body,
        artist: String::new(),
        control: String::new(),
    }
}

/// 从动词后面的文本里识别歌单点播：识别不到歌单字样返回 None。
fn playlist_intent(text: &str) -> Option<Intent> {
    let mut body = text.trim().to_string();
    loop {
        let mut stripped = false;
        for filler in ["一首", "一个", "一下", "一些", "一份", "首", "点"] {
            if let Some(rest) = body.strip_prefix(filler) {
                if !rest.is_empty() {
                    body = rest.trim().to_string();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    let (index, marker) = ["播放列表", "歌单"]
        .iter()
        .find_map(|marker| body.find(marker).map(|index| (index, *marker)))?;
    let before = body[..index].trim().trim_end_matches('的').trim();
    let after = body[index + marker.len()..]
        .trim()
        .trim_start_matches('的')
        .trim();
    let name = if !after.is_empty() { after } else { before };
    let name = name.trim_end_matches('的').trim().to_string();
    Some(Intent {
        kind: Kind::Playlist,
        title: name,
        artist: String::new(),
        control: String::new(),
    })
}

/// 没有请求动词时的兜底：只处理两种明确说法。
fn verb_less(text: &str) -> Intent {
    for suffix in ["的歌曲", "的歌", "的音乐", "的专辑"] {
        if let Some(artist) = text.strip_suffix(suffix).map(str::trim) {
            if !artist.is_empty() && !artist.contains('的') {
                return Intent {
                    kind: Kind::Artist,
                    title: String::new(),
                    artist: artist.to_string(),
                    control: String::new(),
                };
            }
        }
    }
    if let Some(index) = text.find("唱的") {
        if index > 0 && index + "唱的".len() < text.len() {
            let artist = text[..index].trim();
            let title = text[index + "唱的".len()..].trim();
            if !artist.is_empty() && !title.is_empty() {
                return Intent {
                    kind: Kind::Song,
                    title: title.to_string(),
                    artist: artist.to_string(),
                    control: String::new(),
                };
            }
        }
    }
    none()
}

fn none() -> Intent {
    Intent {
        kind: Kind::None,
        title: String::new(),
        artist: String::new(),
        control: String::new(),
    }
}

fn control_of(text: &str) -> Option<&'static str> {
    const CONTROLS: &[(&str, &str)] = &[
        ("暂停", "pause"),
        ("暂停播放", "pause"),
        ("暂停一下", "pause"),
        ("先暂停", "pause"),
        ("继续", "resume"),
        ("继续播放", "resume"),
        ("接着放", "resume"),
        ("接着播", "resume"),
        ("下一首", "next"),
        ("下一曲", "next"),
        ("切歌", "next"),
        ("换一首", "next"),
        ("换首歌", "next"),
        ("换一首歌", "next"),
        ("播放下一首", "next"),
        ("上一首", "previous"),
        ("上一曲", "previous"),
        ("播放上一首", "previous"),
        ("停止", "stop"),
        ("停止播放", "stop"),
        ("别放了", "stop"),
        ("关闭音乐", "stop"),
        ("停止音乐", "stop"),
    ];
    CONTROLS
        .iter()
        .find(|(word, _)| *word == text)
        .map(|(_, control)| *control)
}

/// 请求动词，长的放前面，保证「给我放」不被「放」抢先匹配。
const VERBS: &[&str] = &[
    "随便放",
    "随便来",
    "随机播放",
    "我想听一下",
    "我想听",
    "我要听",
    "给我放",
    "帮我放",
    "给我播放",
    "帮我播放",
    "给我唱",
    "我想听听",
    "播放一下",
    "播放",
    "放一下",
    "来一个",
    "来一首",
    "来首",
    "来点",
    "想听",
    "唱一首",
    "唱首",
    "点一首",
    "放",
];

/// 动词后面可能跟的量词和口头语。
const FILLERS: &[&str] = &["一首", "首", "一个", "一下", "一些", "点", "些"];

/// 「放」这些词开头时不是点歌。
const NOT_A_REQUEST: &[&str] = &["假", "心", "弃", "学", "下", "大", "松", "开"];

/// 这些是「放」的对象，但不是音乐。
const NON_MUSIC: &[&str] = &[
    "新闻",
    "故事",
    "相声",
    "评书",
    "小说",
    "电台",
    "广播",
    "有声书",
    "白噪音",
    "天气",
    "英语",
    "单词",
    "笑话",
    "播客",
    "节目",
    "电影",
    "电视",
    "视频",
    "动画片",
    "闹钟",
    "雨声",
    "海浪声",
    "睡前",
    "古诗",
    "课文",
];

/// 「随便放点」之类的泛指。
const GENERIC: &[&str] = &[
    "",
    "歌",
    "音乐",
    "歌曲",
    "首歌",
    "一首歌",
    "好听的",
    "好听的歌",
    "随便",
    "随机",
    "随便一首",
    "随机一首",
    "随便放",
    "流行歌",
    "流行音乐",
    "我的歌",
];

/// 动词本身已表达「随便放点」的意思。
const RANDOM_VERBS: &[&str] = &["随便放", "随便来", "随机播放", "随便"];

/// 指代上一首、无法单独解析的说法。
const FOLLOW_UPS: &[&str] = &["这首歌", "这个歌", "这首", "那首", "那首歌", "它"];

fn strip_verb(text: &str) -> Option<String> {
    for verb in VERBS {
        let Some(rest) = text.strip_prefix(verb) else {
            continue;
        };
        // 单独的「放」要排除「放假」「放心」这类常用词。
        if *verb == "放" && NOT_A_REQUEST.iter().any(|word| rest.starts_with(word)) {
            return None;
        }
        return Some(rest.trim().to_string());
    }
    None
}

fn trim_affixes(text: &str) -> String {
    let mut body = text.to_string();
    loop {
        let mut stripped = false;
        for filler in FILLERS {
            if let Some(rest) = body.strip_prefix(filler) {
                if !rest.is_empty() {
                    // 「点歌的人」这种歌名里的「点」不能删。
                    if *filler == "点" && rest.starts_with("歌的") {
                        continue;
                    }
                    body = rest.trim().to_string();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    let mut explicit_title = false;
    for prefix in ["歌曲", "单曲", "歌名叫", "一首叫", "叫"] {
        if let Some(rest) = body.strip_prefix(prefix) {
            if !rest.is_empty() {
                body = rest.trim().to_string();
                explicit_title = true;
            }
        }
    }
    // 「一首叫成都的歌」：剥掉「叫」之后，尾巴的「的歌」是量词不是歌手。
    if explicit_title {
        for suffix in ["的歌曲", "的歌"] {
            if let Some(rest) = body.strip_suffix(suffix) {
                if !rest.is_empty() {
                    body = rest.trim().to_string();
                }
            }
        }
    }
    for suffix in ["这首歌曲", "这首歌", "这首", "这个歌", "的音乐吧"] {
        if let Some(rest) = body.strip_suffix(suffix) {
            if !rest.is_empty() {
                body = rest.trim().to_string();
            }
        }
    }
    body
}

/// 去掉标点、口头语，得到便于规则匹配的文本。
mod unicode_segmentation_free {
    pub fn normalize(text: &str) -> String {
        let trimmed: String = text
            .trim()
            .chars()
            .map(|ch| {
                if ch.is_ascii_punctuation() || is_cjk_punct(ch) {
                    ' '
                } else {
                    ch
                }
            })
            .collect();
        let mut value = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
        for prefix in ["小爱同学", "小爱"] {
            if let Some(rest) = value.strip_prefix(prefix) {
                value = rest.trim().to_string();
            }
        }
        for prefix in ["请", "帮我", "麻烦"] {
            // 「帮我放」「帮我播放」是请求动词的一部分，不能删。
            if value.starts_with(prefix)
                && !value.starts_with("帮我放")
                && !value.starts_with("帮我播放")
            {
                if let Some(rest) = value.strip_prefix(prefix) {
                    value = rest.trim().to_string();
                }
            }
        }
        for suffix in ["吧", "呗", "好吗", "好不好", "可以吗", "啊", "呀"] {
            if let Some(rest) = value.strip_suffix(suffix) {
                value = rest.trim().to_string();
            }
        }
        value
    }

    fn is_cjk_punct(ch: char) -> bool {
        matches!(
            ch,
            '，' | '。'
                | '！'
                | '？'
                | '、'
                | '；'
                | '：'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '（'
                | '）'
                | '《'
                | '》'
                | '…'
                | '—'
                | '～'
                | '·'
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_words_are_recognised() {
        assert_eq!(parse("暂停").control, "pause");
        assert_eq!(parse("暂停一下").control, "pause");
        assert_eq!(parse("下一首").control, "next");
        assert_eq!(parse("换一首歌").control, "next");
        assert_eq!(parse("继续播放").control, "resume");
        assert_eq!(parse("别放了").control, "stop");
        assert_eq!(parse("暂停").kind, Kind::Control);
    }

    #[test]
    fn song_with_artist() {
        let intent = parse("放一首成都");
        assert_eq!(intent.kind, Kind::Song);
        assert_eq!(intent.title, "成都");

        let intent = parse("给我放周杰伦的晴天");
        assert_eq!(intent.kind, Kind::Song);
        assert_eq!(intent.title, "晴天");
        assert_eq!(intent.artist, "周杰伦");

        let intent = parse("周杰伦唱的稻香");
        assert_eq!(intent.title, "稻香");
        assert_eq!(intent.artist, "周杰伦");
    }

    #[test]
    fn artist_only() {
        let intent = parse("来点周杰伦的歌");
        assert_eq!(intent.kind, Kind::Artist);
        assert_eq!(intent.artist, "周杰伦");
    }

    #[test]
    fn random_music() {
        assert_eq!(parse("随便放一首歌").kind, Kind::Random);
        assert_eq!(parse("放点音乐").kind, Kind::Random);
        assert_eq!(parse("随机播放").kind, Kind::Random);
    }

    #[test]
    fn playlist_requests() {
        let intent = parse("播放来点古风歌单");
        assert_eq!(intent.kind, Kind::Playlist);
        assert_eq!(intent.title, "来点古风");
        assert_eq!(intent.playlist_keyword(), Some("来点古风"));
        assert_eq!(intent.play_keyword(), None);
        assert_eq!(intent.label(), "歌单 · 来点古风");

        let intent = parse("来点古风的歌单");
        assert_eq!(intent.kind, Kind::Playlist);
        assert_eq!(intent.title, "古风");

        let intent = parse("播放歌单 随便来点");
        assert_eq!(intent.kind, Kind::Playlist);
        assert_eq!(intent.title, "随便来点");

        let intent = parse("放歌单");
        assert_eq!(intent.kind, Kind::Playlist);
        assert_eq!(intent.title, "");
        assert_eq!(intent.label(), "歌单 · 随机");
        assert_eq!(intent.playlist_keyword(), Some(""));
    }

    #[test]
    fn non_music_is_left_to_xiaoai() {
        assert_eq!(parse("放新闻").kind, Kind::None);
        assert_eq!(parse("讲个故事").kind, Kind::None);
        assert_eq!(parse("今天天气怎么样").kind, Kind::None);
        assert_eq!(parse("放假").kind, Kind::None);
        assert_eq!(parse("").kind, Kind::None);
    }

    #[test]
    fn fillers_and_suffixes_are_trimmed() {
        assert_eq!(parse("播放一下这首歌").title, "");
        assert_eq!(parse("我想听一首叫成都的歌").title, "成都");
        assert_eq!(parse("小爱同学，放一首成都吧").title, "成都");
    }

    #[test]
    fn only_music_requests_yield_a_keyword() {
        assert_eq!(parse("放一首成都").play_keyword().as_deref(), Some("成都"));
        assert_eq!(parse("来点周杰伦的歌").play_keyword().as_deref(), Some("周杰伦"));
        assert_eq!(parse("随便放一首歌").play_keyword().as_deref(), Some(""));
        // 控制类不能触发点歌
        assert_eq!(parse("暂停").play_keyword(), None);
        assert_eq!(parse("下一首").play_keyword(), None);
        assert_eq!(parse("停止").play_keyword(), None);
        // 非音乐口令更不能
        assert_eq!(parse("放新闻").play_keyword(), None);
        assert_eq!(parse("三十分钟后叫我").play_keyword(), None);
    }

    #[test]
    fn label_reads_naturally() {
        assert_eq!(parse("放一首成都").label(), "点歌 · 成都");
        assert_eq!(parse("暂停").label(), "控制 · 暂停");
        assert_eq!(parse("随便放一首歌").label(), "随机播放");
    }
}
