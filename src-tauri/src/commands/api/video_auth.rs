//! 视频音频解析的 Cookie 与自定义请求头设置。
//!
//! 凭据存在应用数据目录的独立文件里，不进入设置快照或 API 响应；
//! 保存后立即刷新进程内缓存，解析、链接刷新与下载立即生效。

use hotdownloader_core::platforms::video_audio::headers::{self, Store};
use serde_json::Value;
use tauri::{command, AppHandle, Manager};

fn store(app: &AppHandle) -> Result<Store, String> {
    Ok(Store::new(
        app.path()
            .app_data_dir()
            .map_err(|error| error.to_string())?
            .join("video-parse-auth.json"),
    ))
}

/// 只返回各平台的配置状态、Cookie 键名与请求头名称，绝不回显值。
#[command]
pub async fn get_video_auth_status(app: AppHandle) -> Result<headers::Status, String> {
    store(&app)?.status()
}

#[command]
pub async fn save_video_auth(
    app: AppHandle,
    platform: String,
    cookie: Option<String>,
    headers_text: Option<String>,
) -> Result<headers::Status, String> {
    let raw: Value = headers_text
        .map(|text| Value::String(text))
        .unwrap_or(Value::Null);
    let headers = (!raw.is_null()).then_some(&raw);
    store(&app)?.save(&platform, cookie.as_deref(), headers)
}

#[command]
pub async fn clear_video_auth(app: AppHandle, platform: Option<String>) -> Result<(), String> {
    store(&app)?.clear(platform.as_deref())
}
