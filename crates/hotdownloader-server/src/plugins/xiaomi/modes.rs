//! 音箱模式表：每台音箱是「不接入 / 观察 / 接管」，落 `data/plugins.json` 的 `xiaomi` 段。
//!
//! 默认不接入。观察只读音箱状态、不出声，适合先看几天再交权；接管才允许推送与打断。

use std::collections::HashMap;
use std::path::Path;

use hotdownloader_xiaomi::Speaker;
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpeakerMode {
    /// 不接入：只出现在列表里。
    #[default]
    Off,
    /// 观察：只记录，不推送。
    Observe,
    /// 接管：允许推送、打断与还音量。
    Takeover,
}

impl SpeakerMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SpeakerMode::Off => "off",
            SpeakerMode::Observe => "observe",
            SpeakerMode::Takeover => "takeover",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "off" | "none" | "idle" => Some(SpeakerMode::Off),
            "observe" => Some(SpeakerMode::Observe),
            "takeover" => Some(SpeakerMode::Takeover),
            _ => None,
        }
    }
}

/// 一台音箱 + 本地模式。
#[derive(Debug, Clone)]
pub struct SpeakerRow {
    pub speaker: Speaker,
    pub mode: SpeakerMode,
}

impl SpeakerRow {
    pub fn new(speaker: Speaker, mode: SpeakerMode) -> Self {
        Self { speaker, mode }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "deviceId": self.speaker.device_id,
            "name": self.speaker.name,
            "alias": self.speaker.alias,
            "displayName": self.speaker.display_name(),
            "model": self.speaker.model,
            "hardware": self.speaker.hardware,
            "online": self.speaker.online(),
            "mode": self.mode.as_str(),
        })
    }
}

/// 读出已保存的模式。文件不存在或结构不对都当作空表。
pub fn read(plugins_path: &Path) -> HashMap<String, SpeakerMode> {
    let Some(root) = std::fs::read_to_string(plugins_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
    else {
        return HashMap::new();
    };
    let Some(map) = root["xiaomi"]["speakers"].as_object() else {
        return HashMap::new();
    };
    map.iter()
        .filter_map(|(device_id, value)| {
            let mode = SpeakerMode::parse(value.as_str()?)?;
            Some((device_id.clone(), mode))
        })
        .collect()
}

/// 写回模式，保留 `plugins.json` 里其他插件的段落。
pub fn write_speakers(
    plugins_path: &Path,
    modes: &HashMap<String, SpeakerMode>,
) -> Result<(), String> {
    update_xiaomi(plugins_path, |section| {
        let speakers: serde_json::Map<String, Value> = modes
            .iter()
            .map(|(device_id, mode)| (device_id.clone(), json!(mode.as_str())))
            .collect();
        section["speakers"] = Value::Object(speakers);
    })
}

/// 对 `plugins.json` 的 `xiaomi` 段做一次读改写，保留同段里的其它键。
///
/// 模式和轮询参数写的是同一段，各自都只能改自己的键，不能整体覆盖。
pub fn update_xiaomi(
    plugins_path: &Path,
    apply: impl FnOnce(&mut Value),
) -> Result<(), String> {
    let mut root = std::fs::read_to_string(plugins_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if !root["xiaomi"].is_object() {
        root["xiaomi"] = json!({});
    }
    if let Some(section) = root.get_mut("xiaomi") {
        apply(section);
    }
    let bytes = serde_json::to_vec_pretty(&root).map_err(|error| error.to_string())?;
    let temporary = plugins_path.with_extension("json.tmp");
    std::fs::write(&temporary, bytes).map_err(|error| format!("写入插件配置失败: {error}"))?;
    std::fs::rename(&temporary, plugins_path)
        .map_err(|error| format!("保存插件配置失败: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_prints_modes() {
        assert_eq!(SpeakerMode::parse("Takeover"), Some(SpeakerMode::Takeover));
        assert_eq!(SpeakerMode::parse(" observe "), Some(SpeakerMode::Observe));
        assert_eq!(SpeakerMode::parse("off"), Some(SpeakerMode::Off));
        assert_eq!(SpeakerMode::parse("weird"), None);
        assert_eq!(SpeakerMode::default(), SpeakerMode::Off);
    }

    #[test]
    fn round_trips_through_plugins_json() {
        let root = std::env::temp_dir().join(format!(
            "hdx-modes-{}-{}",
            std::process::id(),
            hotdownloader_xiaomi::client::now_millis()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("plugins.json");
        // 先放一个别的插件的段落，写回时不能被覆盖。
        std::fs::write(&path, r#"{"casting":{"enabled":true}}"#).unwrap();

        let mut modes = HashMap::new();
        modes.insert("dev-1".to_string(), SpeakerMode::Takeover);
        write_speakers(&path, &modes).unwrap();

        let reloaded = read(&path);
        assert_eq!(reloaded.get("dev-1"), Some(&SpeakerMode::Takeover));

        let raw = std::fs::read_to_string(&path).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(value["casting"]["enabled"], true);

        let _ = std::fs::remove_dir_all(root);
    }
}
