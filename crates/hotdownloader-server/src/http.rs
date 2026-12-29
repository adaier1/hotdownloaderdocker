//! 独立进程的任务 HTTP 与 SSE 入口。连接只借用进程级运行时，不拥有下载任务。

use std::convert::Infallible;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream;
use hotdownloader_core::download::config::DownloadConfigProvider;
use hotdownloader_core::download::filename::{allocate_unique_name, build_upload_stem, check_name};
use hotdownloader_core::platforms::qqmusic::login::{self as qq_login, LoginCredentialStore};
use hotdownloader_core::settings::patch::{SettingsPatch, SettingsPatchError};
use hotdownloader_core::task::contract::CreateTaskRequest;
use hotdownloader_core::task::service::TaskService;
use http_body_util::{BodyExt, Full, Limited, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

use crate::music::{self, MusicRequest};
use crate::runtime::ServerRuntime;

pub(crate) type HttpBody = http_body_util::combinators::UnsyncBoxBody<Bytes, Infallible>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteRequest {
    #[serde(default)]
    delete_file: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManualLoginRequest {
    uin: String,
    authst: String,
    refresh_token: Option<String>,
    refresh_key: Option<String>,
    access_token: Option<String>,
    openid: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchRemoveRequest {
    task_ids: Vec<String>,
    #[serde(default)]
    delete_file: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadCheckRequest {
    names: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangePasswordRequest {
    current_password: String,
    new_password: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteLibraryRequest {
    paths: Vec<String>,
}

#[derive(Deserialize)]
struct RenameLibraryRequest {
    /// 曲库音频文件路径（只取文件名，限定在下载目录内）。
    path: String,
    /// 新的歌名。
    title: String,
    /// 新的歌手；省略时保持文件名中原有的歌手片段不变。
    artist: Option<String>,
}

pub(crate) fn json_response(status: StatusCode, value: Value) -> Response<HttpBody> {
    let bytes = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header("content-type", "application/json; charset=utf-8")
        .header("cache-control", "no-store")
        .body(Full::new(Bytes::from(bytes)).boxed_unsync())
        .expect("固定的 HTTP 响应头应始终有效")
}

pub(crate) fn error_response(status: StatusCode, message: impl AsRef<str>) -> Response<HttpBody> {
    json_response(status, json!({ "error": message.as_ref() }))
}

fn static_response(web_dir: &Path, url_path: &str) -> Response<HttpBody> {
    let relative = if url_path == "/" {
        "index.html"
    } else {
        url_path.trim_start_matches('/')
    };
    let path = Path::new(relative);
    // 仅允许 Vite 产物中的普通相对路径，阻止请求读取数据目录和进程文件。
    if relative.contains('%')
        || relative.contains('\\')
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return error_response(StatusCode::NOT_FOUND, "静态资源不存在");
    }
    let file = web_dir.join(path);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(_) => return error_response(StatusCode::NOT_FOUND, "静态资源不存在"),
    };
    let content_type = match file.extension().and_then(|ext| ext.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", content_type)
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "same-origin")
        .body(Full::new(Bytes::from(bytes)).boxed_unsync())
        .expect("固定的静态资源响应头应始终有效")
}

pub(crate) async fn read_json(request: Request<Incoming>) -> Result<Value, String> {
    // 限制 API 请求体大小，避免误上传大文件占满服务进程内存。
    let body = Limited::new(request.into_body(), 1024 * 1024);
    let bytes = body
        .collect()
        .await
        .map_err(|error| format!("读取请求体失败: {error}"))?
        .to_bytes();
    serde_json::from_slice(&bytes).map_err(|error| format!("解析 JSON 失败: {error}"))
}

async fn read_optional_json(request: Request<Incoming>) -> Result<Value, String> {
    let body = Limited::new(request.into_body(), 1024 * 1024);
    let bytes = body
        .collect()
        .await
        .map_err(|error| format!("读取请求体失败: {error}"))?
        .to_bytes();
    if bytes.is_empty() {
        Ok(json!({}))
    } else {
        serde_json::from_slice(&bytes).map_err(|error| format!("解析 JSON 失败: {error}"))
    }
}

fn sse_frame(event: &str, data: &str) -> Bytes {
    // serde_json 的字符串不会包含原始换行；任务事件同样以 JSON 编码后发送。
    Bytes::from(format!("event: {event}\ndata: {data}\n\n"))
}

fn event_stream(runtime: Arc<ServerRuntime>) -> Response<HttpBody> {
    let mut events = runtime.events.subscribe();
    let (sender, receiver) = mpsc::channel::<Bytes>(64);

    // 先订阅，再发快照。两者之间发生的更新会作为增量事件补发。
    // 如果消费者落后导致广播队列溢出，则再发一份快照恢复一致性。
    tokio::spawn(async move {
        let snapshot = json!(runtime.tasks.list()).to_string();
        if sender
            .send(sse_frame("task-snapshot", &snapshot))
            .await
            .is_err()
        {
            return;
        }
        let settings = json!(runtime.environment.settings_snapshot()).to_string();
        if sender
            .send(sse_frame("settings-snapshot", &settings))
            .await
            .is_err()
        {
            return;
        }
        let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
        loop {
            tokio::select! {
                event = events.recv() => {
                    let frame = match event {
                        Ok(event) => sse_frame(event.name, &event.data),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            // 设置和任务共用广播队列，丢失增量时两种快照都要补齐。
                            let tasks = json!(runtime.tasks.list()).to_string();
                            let settings = json!(runtime.environment.settings_snapshot()).to_string();
                            if sender.send(sse_frame("settings-snapshot", &settings)).await.is_err() {
                                break;
                            }
                            sse_frame("task-snapshot", &tasks)
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    };
                    if sender.send(frame).await.is_err() {
                        break;
                    }
                }
                _ = heartbeat.tick() => {
                    if sender.send(Bytes::from_static(b": heartbeat\n\n")).await.is_err() {
                        break;
                    }
                }
            }
        }
    });

    let frames = stream::unfold(receiver, |mut receiver| async move {
        receiver
            .recv()
            .await
            .map(|bytes| (Ok::<_, Infallible>(Frame::data(bytes)), receiver))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header("content-type", "text/event-stream; charset=utf-8")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(StreamBody::new(frames).boxed_unsync())
        .expect("固定的 SSE 响应头应始终有效")
}

/// 插件列表。每个插件自带一个卡片动作：`scan` 触发扫描，`sync` 重新读取小爱音箱。
fn plugin_summary(runtime: &ServerRuntime) -> Response<HttpBody> {
    let fnmusic = runtime.plugins.fnmusic();
    let xiaomi = runtime.plugins.xiaomi();
    let last_sync = xiaomi.last_sync().map(|report| {
        let success = report.outcome == "ok";
        let message = if success {
            format!("读出 {} 台音箱", report.count)
        } else if !report.error.is_empty() {
            report.error.clone()
        } else {
            "账号下没有小爱音箱".to_string()
        };
        json!({
            "at": report.at,
            "success": success,
            "message": message,
            "trigger": "读取音箱",
        })
    });
    json_response(
        StatusCode::OK,
        json!({
            "plugins": [
                {
                    "id": "fnmusic",
                    "name": "飞牛音乐库",
                    "description": "下载、上传或删除音乐后自动触发飞牛音乐曲库扫描",
                    "action": "scan",
                    "config": fnmusic.public_view(),
                    "last": fnmusic.last(),
                },
                {
                    "id": "xiaomi",
                    "name": "小米音响",
                    "description": "关联小米账号，读出账号里的小爱音箱并选择接管方式",
                    "action": "sync",
                    "config": xiaomi.card_view(),
                    "last": last_sync,
                }
            ]
        }),
    )
}

/// 单次上传上限。上传流式写入下载目录下的临时文件，不整体占用进程内存。
const MAX_UPLOAD_BYTES: u64 = 512 * 1024 * 1024;

/// 允许上传的扩展名：只接受可直接播放的音频与歌词。
const UPLOAD_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "m4a", "aac", "wav", "ogg", "opus", "wma", "ape", "aiff", "aif", "wv", "lrc",
];

/// 加密容器必须先在客户端解密才能播放，直接拒绝并给出明确提示。
const ENCRYPTED_EXTENSIONS: &[&str] = &[
    "ncm", "mgg", "mflac", "qmc", "qmc0", "qmc2", "qmc3", "qmcflac", "qmcogg", "kgm", "kwm",
];

/// 上传音频到下载目录：文件字节放在请求体，文件名走查询参数 `name`。
/// 不做转码或解密，只做文件名清洗、重名避让和落盘。
async fn handle_upload(
    request: Request<Incoming>,
    runtime: Arc<ServerRuntime>,
) -> Response<HttpBody> {
    if request.method() != Method::POST {
        return error_response(StatusCode::METHOD_NOT_ALLOWED, "上传只支持 POST");
    }
    let query = parse_query(request.uri().query().unwrap_or(""));
    let Some(name) = query
        .get("name")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
    else {
        return error_response(StatusCode::BAD_REQUEST, "缺少文件名参数 name");
    };
    let extension = Path::new(&name)
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ENCRYPTED_EXTENSIONS.contains(&extension.as_str()) {
        return error_response(
            StatusCode::BAD_REQUEST,
            format!("加密格式 .{extension} 不支持上传，请先在客户端解密为普通音频后再上传"),
        );
    }
    if !UPLOAD_EXTENSIONS.contains(&extension.as_str()) {
        return error_response(
            StatusCode::BAD_REQUEST,
            format!("不支持的文件类型 .{extension}；支持常见音频格式与 .lrc 歌词"),
        );
    }

    let target_dir = PathBuf::from(runtime.environment.default_download_dir());
    if let Err(error) = tokio::fs::create_dir_all(&target_dir).await {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("创建下载目录失败: {error}"),
        );
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    // 临时文件保留真实扩展名，标签读取依赖格式探测；以点开头避免曲库扫描。
    let temporary = target_dir.join(format!(
        ".hotdownloader-upload-{}-{stamp}.{extension}",
        std::process::id()
    ));

    let mut file = match tokio::fs::File::create(&temporary).await {
        Ok(file) => file,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("创建临时文件失败: {error}"),
            )
        }
    };
    let mut body = request.into_body();
    let mut written: u64 = 0;
    loop {
        let frame = match body.frame().await {
            Some(Ok(frame)) => frame,
            Some(Err(error)) => {
                let _ = tokio::fs::remove_file(&temporary).await;
                return error_response(
                    StatusCode::BAD_REQUEST,
                    format!("读取上传数据失败: {error}"),
                );
            }
            None => break,
        };
        let Ok(data) = frame.into_data() else {
            continue;
        };
        written += data.len() as u64;
        if written > MAX_UPLOAD_BYTES {
            let _ = tokio::fs::remove_file(&temporary).await;
            return error_response(StatusCode::PAYLOAD_TOO_LARGE, "单个文件不能超过 512MB");
        }
        if let Err(error) = file.write_all(&data).await {
            let _ = tokio::fs::remove_file(&temporary).await;
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("写入上传文件失败: {error}"),
            );
        }
    }
    let flushed = file.flush().await;
    drop(file);
    if let Err(error) = flushed {
        let _ = tokio::fs::remove_file(&temporary).await;
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("写入上传文件失败: {error}"),
        );
    }
    if written == 0 {
        let _ = tokio::fs::remove_file(&temporary).await;
        return error_response(StatusCode::BAD_REQUEST, "上传内容为空");
    }

    // 上传文件按系统命名模板重命名；加密容器或没有标签的文件保留原文件名。
    let template = runtime.environment.current().naming_template;
    let probe_path = temporary.clone();
    let tags = tokio::task::spawn_blocking(move || {
        hotdownloader_core::audio_tags::read_audio_tags(&probe_path)
    })
    .await
    .unwrap_or_default();

    let mut notes: Vec<String> = Vec::new();
    let upload_name = if tags.is_usable() {
        let stem = build_upload_stem(
            &template,
            tags.title.as_deref().unwrap_or(""),
            tags.artist.as_deref().unwrap_or(""),
            tags.album.as_deref().unwrap_or(""),
        );
        match stem {
            Some(stem) => {
                let renamed = format!("{stem}.{extension}");
                if renamed != name {
                    notes.push("已按文件名模板重命名".to_string());
                }
                renamed
            }
            None => name.clone(),
        }
    } else {
        name.clone()
    };

    let (target, final_name) = match allocate_unique_name(&target_dir, &upload_name) {
        Ok(value) => value,
        Err(error) => {
            let _ = tokio::fs::remove_file(&temporary).await;
            return error_response(StatusCode::BAD_REQUEST, error);
        }
    };
    if let Err(error) = tokio::fs::rename(&temporary, &target).await {
        let _ = tokio::fs::remove_file(&temporary).await;
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("保存文件失败: {error}"),
        );
    }

    let size = tokio::fs::metadata(&target)
        .await
        .map(|value| value.len())
        .unwrap_or(written);
    let note = (!notes.is_empty()).then(|| notes.join("；"));
    // 新文件已落盘，通知插件按配置触发音乐库扫描。
    runtime.plugins.notify(crate::plugins::Trigger::Upload);
    json_response(
        StatusCode::OK,
        json!({
            "file": {
                "name": final_name,
                "path": target.to_string_lossy(),
                "size": size,
                "format": extension,
                "note": note,
            }
        }),
    )
}

/// 解析查询字符串并按 URL 规则还原文件名；文件名可能包含百分号编码的中文与空格。
fn parse_query(query: &str) -> std::collections::HashMap<String, String> {
    let mut values = std::collections::HashMap::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        values.insert(decode_component(key), decode_component(value));
    }
    values
}

fn decode_component(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                let high = (bytes[index + 1] as char).to_digit(16);
                let low = (bytes[index + 2] as char).to_digit(16);
                match (high, low) {
                    (Some(high), Some(low)) => {
                        output.push((high * 16 + low) as u8);
                        index += 3;
                    }
                    _ => {
                        output.push(b'%');
                        index += 1;
                    }
                }
            }
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// 所有任务变更都进入共享 TaskService；HTTP 层只做协议解析和响应编码。
pub async fn handle(
    request: Request<Incoming>,
    runtime: Arc<ServerRuntime>,
) -> Result<Response<HttpBody>, Infallible> {
    let path = request.uri().path().to_string();
    if path == "/healthz" {
        // 请求能到达并得到响应，就表示 HTTP 服务仍在运行；下载任务状态不参与判断。
        return Ok(if request.method() == Method::GET {
            json_response(StatusCode::OK, json!({ "status": "ok" }))
        } else {
            error_response(StatusCode::METHOD_NOT_ALLOWED, "健康检查只支持 GET")
        });
    }
    // MCP（Model Context Protocol）Streamable HTTP 入口：自带认证，独立于 /api。
    if path == "/mcp" {
        return Ok(crate::mcp::handle(request, runtime).await);
    }
    // 快捷指令入口：用 URL 里的 key 认证，供手机捷径等脚本直接调用。
    if path == "/api/shortcut/parse" {
        return Ok(crate::shortcut::handle_parse(request, runtime).await);
    }
    if !path.starts_with("/api/") && path != "/api" {
        return Ok(if request.method() == Method::GET {
            static_response(&runtime.web_dir, &path)
        } else {
            error_response(StatusCode::METHOD_NOT_ALLOWED, "静态资源只支持 GET")
        });
    }
    if path == "/api/auth/mode" {
        return Ok(if request.method() == Method::GET {
            json_response(StatusCode::OK, json!({ "mode": runtime.auth().mode() }))
        } else {
            error_response(StatusCode::METHOD_NOT_ALLOWED, "认证模式只支持 GET")
        });
    }
    let authorization = request
        .headers()
        .get("authorization")
        .and_then(|header| header.to_str().ok());
    let authorized = runtime.auth().accepts(authorization);
    // 音箱来取流时不会带账号密码：URL 里的一次性令牌就是凭据（128 位随机、1 小时过期、
    // 只指向一个文件）。这条路由必须放行，否则音箱永远是 401。
    let stream_fetch = request.method() == Method::GET
        && path.starts_with("/api/plugins/xiaomi/stream/");
    if !authorized && !stream_fetch {
        return Ok(error_response(StatusCode::UNAUTHORIZED, "访问凭据无效"));
    }
    if path == "/api/upload" {
        return Ok(handle_upload(request, runtime).await);
    }
    let method = request.method().clone();
    let service = TaskService::new(
        &runtime.tasks,
        &runtime.engine,
        runtime.environment.as_ref(),
    );

    let response = match (method, path.as_str()) {
        (Method::POST, "/api/auth/password") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<ChangePasswordRequest>(value) {
                Ok(input) => {
                    match runtime.change_password(&input.current_password, &input.new_password) {
                        Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
                        Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                    }
                }
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::GET, "/api/plugins") => plugin_summary(&runtime),
        (Method::PUT, "/api/plugins/fnmusic") => match read_json(request).await {
            Ok(value) => match runtime.plugins.fnmusic().apply(&value) {
                Ok(_) => {
                    // 账号或地址可能变了，小米点歌的飞牛曲目缓存一并失效。
                    runtime.plugins.xiaomi().invalidate_music_cache();
                    plugin_summary(&runtime)
                }
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/plugins/fnmusic/test") => {
            // 表单值优先，便于保存前先验证；空 body 则测试已保存的配置。
            let store = runtime.plugins.fnmusic();
            let config = match read_optional_json(request).await {
                Ok(value) if value.as_object().is_some_and(|map| !map.is_empty()) => {
                    store.preview(&value)
                }
                Ok(_) => Ok(store.config()),
                Err(error) => Err(error),
            };
            match config {
                Ok(config) => match crate::plugins::fnmusic::test_login(&config).await {
                    Ok(message) => {
                        json_response(StatusCode::OK, json!({ "ok": true, "message": message }))
                    }
                    Err(error) => {
                        json_response(StatusCode::OK, json!({ "ok": false, "message": error }))
                    }
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::POST, "/api/plugins/fnmusic/libraries") => {
            // 与测试连接一致：优先用表单值登录，空 body 则用已保存配置。
            let store = runtime.plugins.fnmusic();
            let config = match read_optional_json(request).await {
                Ok(value) if value.as_object().is_some_and(|map| !map.is_empty()) => {
                    store.preview(&value)
                }
                Ok(_) => Ok(store.config()),
                Err(error) => Err(error),
            };
            match config {
                Ok(config) => match crate::plugins::fnmusic::list_library_options(&config).await {
                    Ok(libraries) => json_response(
                        StatusCode::OK,
                        json!({ "ok": true, "libraries": libraries, "message": "" }),
                    ),
                    Err(error) => json_response(
                        StatusCode::OK,
                        json!({ "ok": false, "libraries": [], "message": error }),
                    ),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::POST, "/api/plugins/fnmusic/scan") => {
            let report = runtime
                .plugins
                .scan_now(crate::plugins::Trigger::Manual)
                .await;
            json_response(StatusCode::OK, json!(report))
        }
        (Method::GET, "/api/plugins/xiaomi") => {
            json_response(StatusCode::OK, runtime.plugins.xiaomi().view())
        }
        (Method::POST, "/api/plugins/xiaomi/qr") => {
            // 登录失败属于「用户没扫成」，按 200 + ok:false 返回，前端好展示原因。
            match runtime.plugins.xiaomi().start_qr().await {
                Ok(qr) => json_response(StatusCode::OK, json!({ "ok": true, "qr": qr })),
                Err(error) => json_response(StatusCode::OK, json!({ "ok": false, "message": error })),
            }
        }
        (Method::GET, "/api/plugins/xiaomi/qr") => json_response(
            StatusCode::OK,
            json!({ "qr": runtime.plugins.xiaomi().qr_view() }),
        ),
        (Method::POST, "/api/plugins/xiaomi/qr/cancel") => {
            runtime.plugins.xiaomi().cancel_qr();
            json_response(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::POST, "/api/plugins/xiaomi/sync") => {
            json_response(StatusCode::OK, runtime.plugins.xiaomi().sync().await)
        }
        // 音箱来拉流：令牌一次性、带有效期，路径里没有任何文件名；音频从飞牛音乐代理过来。
        (Method::GET, path) if path.starts_with("/api/plugins/xiaomi/stream/") => {
            let token = path.trim_start_matches("/api/plugins/xiaomi/stream/");
            match runtime.plugins.xiaomi().stream_token(token) {
                None => error_response(StatusCode::NOT_FOUND, "取流地址已失效"),
                Some(entry) => {
                    if entry.mark_fetched() {
                        log::info!("[插件] 音箱来取流：{}", entry.name);
                    }
                    let range = request
                        .headers()
                        .get(hyper::header::RANGE)
                        .and_then(|value| value.to_str().ok())
                        .map(str::to_string);
                    match runtime
                        .plugins
                        .xiaomi()
                        .open_fn_stream(&entry.guid, range.as_deref())
                        .await
                    {
                        Err(error) => {
                            log::warn!("[插件] 飞牛取流失败（{}）：{error}", entry.name);
                            error_response(
                                StatusCode::BAD_GATEWAY,
                                format!("飞牛音乐取流失败：{error}"),
                            )
                        }
                        Ok(upstream) => {
                            let status = StatusCode::from_u16(upstream.status().as_u16())
                                .unwrap_or(StatusCode::OK);
                            let upstream_headers = upstream.headers().clone();
                            let mut builder = Response::builder().status(status);
                            for name in [
                                "content-type",
                                "content-length",
                                "content-range",
                                "accept-ranges",
                                "etag",
                                "last-modified",
                                "cache-control",
                            ] {
                                if let Some(value) = upstream_headers.get(name) {
                                    builder = builder.header(name, value.clone());
                                }
                            }
                            if upstream_headers.get("content-type").is_none() {
                                builder = builder.header(
                                    "content-type",
                                    crate::plugins::xiaomi::stream::content_type(&entry.name),
                                );
                            }
                            let body_stream = futures_util::stream::unfold(
                                upstream,
                                |mut response| async move {
                                    match response.chunk().await {
                                        Ok(Some(chunk)) => Some((
                                            Ok::<Frame<Bytes>, Infallible>(Frame::data(chunk)),
                                            response,
                                        )),
                                        Ok(None) => None,
                                        Err(error) => {
                                            log::warn!("[插件] 飞牛取流转发中断：{error}");
                                            None
                                        }
                                    }
                                },
                            );
                            match builder.body(StreamBody::new(body_stream).boxed_unsync()) {
                                Ok(response) => response,
                                Err(error) => error_response(
                                    StatusCode::BAD_GATEWAY,
                                    format!("构造取流响应失败：{error}"),
                                ),
                            }
                        }
                    }
                }
            }
        }
        // 飞牛音乐歌单列表：曲库页展示与点播入口。
        (Method::GET, "/api/plugins/xiaomi/playlists") => {
            match runtime.plugins.xiaomi().fn_playlists_view().await {
                Ok(playlists) => json_response(
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "message": "",
                        "total": playlists.len(),
                        "playlists": playlists,
                    }),
                ),
                Err(error) => json_response(
                    StatusCode::OK,
                    json!({ "ok": false, "message": error, "total": 0, "playlists": [] }),
                ),
            }
        }
        // 点播歌单：拉取歌单曲目建立播放队列，从第一首开始推流。
        (Method::POST, "/api/plugins/xiaomi/playlist") => match read_json(request).await {
            Ok(value) => {
                let guid = value
                    .get("playlistGuid")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let requested = value
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let xiaomi = runtime.plugins.xiaomi();
                let device = if requested.is_empty() {
                    xiaomi.first_takeover_device().unwrap_or_default()
                } else {
                    requested
                };
                if guid.is_empty() {
                    error_response(StatusCode::BAD_REQUEST, "缺少歌单 ID")
                } else if device.is_empty() {
                    error_response(StatusCode::BAD_REQUEST, "没有处于「接管」状态的音箱")
                } else if xiaomi.stream_base().is_none() {
                    error_response(
                        StatusCode::BAD_REQUEST,
                        "无法确定局域网推流地址，请为服务设置 HOTDOWNLOADER_STREAM_BASE=http://<本机局域网IP>:<端口>",
                    )
                } else {
                    let hardware = xiaomi.hardware_of(&device);
                    match xiaomi.play_playlist_guid(&device, &hardware, &guid).await {
                        Ok(report) => json_response(
                            StatusCode::OK,
                            json!({
                                "ok": report.ok,
                                "message": report.message.clone(),
                                "report": report,
                                "queue": xiaomi.queue_view_json(),
                            }),
                        ),
                        Err(error) => json_response(
                            StatusCode::OK,
                            json!({
                                "ok": false,
                                "message": error,
                                "report": Value::Null,
                                "queue": xiaomi.queue_view_json(),
                            }),
                        ),
                    }
                }
            }
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::GET, "/api/plugins/xiaomi/queue") => {
            let queue = runtime.plugins.xiaomi().queue_view_json();
            json_response(StatusCode::OK, json!({ "queue": queue }))
        }
        // 队列控制：上一首 / 下一首 / 停止（面板按钮，与语音口令共用同一套队列）。
        (Method::POST, "/api/plugins/xiaomi/queue/control") => match read_json(request).await {
            Ok(value) => {
                let action = value
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let requested = value
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let xiaomi = runtime.plugins.xiaomi();
                let device = if requested.is_empty() {
                    xiaomi.first_takeover_device().unwrap_or_default()
                } else {
                    requested
                };
                if device.is_empty() {
                    error_response(StatusCode::BAD_REQUEST, "没有处于「接管」状态的音箱")
                } else {
                    let hardware = xiaomi.hardware_of(&device);
                    match action.as_str() {
                        "next" | "previous" => {
                            let delta = if action == "next" { 1 } else { -1 };
                            let payload = match xiaomi.step_queue(&device, &hardware, delta).await {
                                None => json!({
                                    "ok": false,
                                    "message": "当前没有播放队列",
                                    "report": Value::Null,
                                    "queue": xiaomi.queue_view_json(),
                                }),
                                Some(Ok(report)) => json!({
                                    "ok": report.ok,
                                    "message": report.message.clone(),
                                    "report": report,
                                    "queue": xiaomi.queue_view_json(),
                                }),
                                Some(Err(error)) => json!({
                                    "ok": false,
                                    "message": error,
                                    "report": Value::Null,
                                    "queue": xiaomi.queue_view_json(),
                                }),
                            };
                            json_response(StatusCode::OK, payload)
                        }
                        "stop" => match xiaomi.stop_playback(&device).await {
                            Ok(()) => json_response(
                                StatusCode::OK,
                                json!({
                                    "ok": true,
                                    "message": "已停止播放",
                                    "report": Value::Null,
                                    "queue": xiaomi.queue_view_json(),
                                }),
                            ),
                            Err(error) => json_response(
                                StatusCode::OK,
                                json!({
                                    "ok": false,
                                    "message": error,
                                    "report": Value::Null,
                                    "queue": xiaomi.queue_view_json(),
                                }),
                            ),
                        },
                        _ => error_response(StatusCode::BAD_REQUEST, "action 只支持 next / previous / stop"),
                    }
                }
            }
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        // 手动点歌：推流地址由服务端按局域网地址确定，不取请求 Host（避免 FRP 绕行）。
        (Method::POST, "/api/plugins/xiaomi/play") => match read_json(request).await {
            Ok(value) => {
                let keyword = value
                    .get("keyword")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let device = value
                    .get("deviceId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let xiaomi = runtime.plugins.xiaomi();
                let device = if device.is_empty() {
                    xiaomi.first_takeover_device().unwrap_or_default()
                } else {
                    device
                };
                if device.is_empty() {
                    error_response(StatusCode::BAD_REQUEST, "没有处于「接管」状态的音箱")
                } else if xiaomi.stream_base().is_none() {
                    error_response(
                        StatusCode::BAD_REQUEST,
                        "无法确定局域网推流地址，请为服务设置 HOTDOWNLOADER_STREAM_BASE=http://<本机局域网IP>:<端口>",
                    )
                } else {
                    let base = xiaomi.stream_base().unwrap_or_default();
                    let report = xiaomi.play_and_record(&device, &keyword, &base).await;
                    json_response(StatusCode::OK, json!(report))
                }
            }
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::GET, "/api/plugins/xiaomi/tracks") => {
            let query = parse_query(request.uri().query().unwrap_or(""));
            let keyword = query.get("q").cloned().unwrap_or_default();
            let limit = query
                .get("limit")
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(200);
            let xiaomi = runtime.plugins.xiaomi();
            match xiaomi.fn_tracks_view(&keyword, limit).await {
                Ok((total, tracks)) => {
                    let items: Vec<Value> = tracks
                        .iter()
                        .map(|track| {
                            json!({
                                "guid": track.guid,
                                "title": track.title,
                                "artist": track.artist_text(),
                                "album": track.album,
                                "durationMs": track.duration_ms,
                                "format": track.format,
                            })
                        })
                        .collect();
                    json_response(
                        StatusCode::OK,
                        json!({ "ok": true, "message": "", "total": total, "tracks": items }),
                    )
                }
                Err(error) => json_response(
                    StatusCode::OK,
                    json!({ "ok": false, "message": error, "total": 0, "tracks": [] }),
                ),
            }
        }
        (Method::GET, "/api/plugins/xiaomi/misses") => {
            let state = request
                .uri()
                .query()
                .and_then(|query| query.split('&').find_map(|pair| pair.strip_prefix("state=")))
                .map(str::to_string);
            let rows = runtime.plugins.xiaomi().misses(state.as_deref());
            json_response(StatusCode::OK, json!({ "misses": rows }))
        }
        (Method::POST, "/api/plugins/xiaomi/misses/prune") => {
            let days = match read_json(request).await {
                Ok(value) => value.get("days").and_then(Value::as_i64).unwrap_or(30),
                Err(_) => 30,
            };
            let removed = runtime.plugins.xiaomi().prune_misses(days);
            json_response(StatusCode::OK, json!({ "ok": true, "removed": removed }))
        }
        (Method::POST, "/api/plugins/xiaomi/misses/ignore") => match read_json(request).await {
            Ok(value) => {
                let id = value.get("id").and_then(Value::as_i64).unwrap_or(0);
                if runtime.plugins.xiaomi().ignore_miss(id) {
                    json_response(StatusCode::OK, json!({ "ok": true }))
                } else {
                    error_response(StatusCode::NOT_FOUND, "没有这条缺歌记录")
                }
            }
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/plugins/xiaomi/stop") => {
            let xiaomi = runtime.plugins.xiaomi();
            match xiaomi.first_takeover_device() {
                Some(device) => match xiaomi.stop_playback(&device).await {
                    Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
                    Err(error) => json_response(
                        StatusCode::OK,
                        json!({ "ok": false, "message": error }),
                    ),
                },
                None => error_response(StatusCode::BAD_REQUEST, "没有处于「接管」状态的音箱"),
            }
        }
        (Method::GET, "/api/plugins/xiaomi/play") => match runtime.plugins.xiaomi().last_play() {
            Some(report) => json_response(StatusCode::OK, json!(report)),
            None => json_response(StatusCode::OK, Value::Null),
        },
        (Method::GET, "/api/plugins/xiaomi/listening") => {
            json_response(StatusCode::OK, runtime.plugins.xiaomi().listening_view())
        }
        (Method::PUT, "/api/plugins/xiaomi/polling") => match read_json(request).await {
            Ok(value) => match runtime.plugins.xiaomi().apply_polling(&value) {
                Ok(settings) => json_response(StatusCode::OK, json!(settings)),
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/plugins/xiaomi/heard/read") => {
            // 手动读一次：失败照实返回，页面据此判断是不是被限流或令牌过期。
            match runtime.plugins.xiaomi().read_now(None).await {
                Ok(records) => json_response(
                    StatusCode::OK,
                    json!({ "ok": true, "records": records }),
                ),
                Err(error) => {
                    json_response(StatusCode::OK, json!({ "ok": false, "message": error }))
                }
            }
        }
        (Method::DELETE, "/api/plugins/xiaomi") => match runtime.plugins.xiaomi().unlink() {
            Ok(()) => plugin_summary(&runtime),
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::PUT, path) if path.starts_with("/api/plugins/xiaomi/speakers/") => {
            let device_id = path
                .trim_start_matches("/api/plugins/xiaomi/speakers/")
                .to_string();
            if device_id.is_empty() {
                error_response(StatusCode::BAD_REQUEST, "缺少音箱 ID")
            } else {
                match read_json(request).await {
                    Ok(value) => {
                        let mode = value.get("mode").and_then(Value::as_str).unwrap_or_default();
                        match crate::plugins::xiaomi::modes::SpeakerMode::parse(mode) {
                            Some(mode) => match runtime.plugins.xiaomi().set_mode(&device_id, mode) {
                                Ok(()) => {
                                    json_response(StatusCode::OK, runtime.plugins.xiaomi().view())
                                }
                                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                            },
                            None => error_response(StatusCode::BAD_REQUEST, "音箱模式无效"),
                        }
                    }
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                }
            }
        }
        (Method::POST, "/api/upload/check") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<UploadCheckRequest>(value) {
                Ok(input) => {
                    // 一次最多检查 200 个名字，避免超长请求拖慢目录扫描。
                    let target_dir = PathBuf::from(runtime.environment.default_download_dir());
                    let items: Vec<Value> = input
                        .names
                        .iter()
                        .take(200)
                        .map(|name| match check_name(&target_dir, name) {
                            Ok(result) => json!({
                                "name": name,
                                "exists": result.exists,
                                "suggested": result.suggested,
                            }),
                            Err(error) => json!({ "name": name, "error": error }),
                        })
                        .collect();
                    json_response(StatusCode::OK, json!({ "items": items }))
                }
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::GET, "/api/mcp") => json_response(
            StatusCode::OK,
            json!({ "key": runtime.mcp_key.value() }),
        ),
        (Method::POST, "/api/mcp/reset") => match runtime.mcp_key.reset() {
            Ok(key) => json_response(StatusCode::OK, json!({ "key": key })),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
        },
        (Method::GET, "/api/shortcut") => json_response(
            StatusCode::OK,
            json!({ "key": runtime.shortcut_key.value() }),
        ),
        (Method::POST, "/api/shortcut/reset") => match runtime.shortcut_key.reset() {
            Ok(key) => json_response(StatusCode::OK, json!({ "key": key })),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
        },
        (Method::GET, "/api/notify") => {
            json_response(StatusCode::OK, json!(runtime.notify.snapshot()))
        }
        (Method::POST, "/api/notify") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<crate::notify::NotifyConfigData>(value) {
                Ok(data) => match runtime.notify.save(data) {
                    Ok(saved) => json_response(StatusCode::OK, json!(saved)),
                    Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/notify/test") => match runtime.notify.send_test().await {
            Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::GET, "/api/tasks") => json_response(StatusCode::OK, json!(service.load_tasks())),
        // 运行日志：网页端只读服务端快照，换设备、清缓存或更换端口后记录仍在。
        (Method::GET, "/api/logs") => json_response(StatusCode::OK, json!(runtime.logs.list())),
        (Method::POST, "/api/logs") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<crate::logs::LogInput>(value) {
                Ok(input) => match runtime.logs.append(input) {
                    Ok(entry) => {
                        // 回显给同一用户的其他页面；提交页按 id 去重，不会出现两条。
                        runtime
                            .events
                            .send("log-appended", crate::logs::to_event_data(&entry));
                        json_response(StatusCode::OK, json!(entry))
                    }
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/logs/clear") => {
            runtime.logs.clear();
            runtime.events.send("log-cleared", "[]".to_string());
            json_response(StatusCode::OK, json!({ "ok": true }))
        }
        (Method::GET, "/api/events") => event_stream(runtime),
        // 汽水登录 Cookie：只返回配置状态与键名，不回显值。
        (Method::GET, "/api/qishui/cookie") => match runtime.qishui_store.status() {
            Ok(status) => json_response(StatusCode::OK, json!(status)),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
        },
        (Method::POST, "/api/qishui/cookie") => match read_json(request).await {
            Ok(value) => {
                let cookie = value["cookie"].as_str().unwrap_or_default();
                match runtime.qishui_store.save_cookie(cookie) {
                    Ok(status) => json_response(StatusCode::OK, json!(status)),
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                }
            }
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::GET, "/api/qishui/signer") => json_response(
            StatusCode::OK,
            json!(hotdownloader_core::platforms::qishui::signer::status()),
        ),
        (Method::DELETE, "/api/qishui/cookie") => match runtime.qishui_store.clear() {
            Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
        },
        // 视频音频解析的 Cookie 与自定义请求头：按平台分别保存，只回显状态与名称，不回显值。
        (Method::GET, "/api/video-auth") => match runtime.video_auth.status() {
            Ok(status) => json_response(StatusCode::OK, json!(status)),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
        },
        (Method::POST, "/api/video-auth") => match read_json(request).await {
            Ok(value) => match value.get("platform").and_then(Value::as_str) {
                Some(platform) => {
                    let cookie = value.get("cookie").and_then(Value::as_str);
                    let headers = value.get("headers").filter(|item| !item.is_null());
                    match runtime.video_auth.save(platform, cookie, headers) {
                        Ok(status) => json_response(StatusCode::OK, json!(status)),
                        Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                    }
                }
                None => error_response(
                    StatusCode::BAD_REQUEST,
                    "缺少 platform（douyin / kuaishou / redbook / weibo / xigua）",
                ),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::DELETE, "/api/video-auth") => {
            let query = parse_query(request.uri().query().unwrap_or(""));
            let platform = query.get("platform").map(String::as_str);
            match runtime.video_auth.clear(platform) {
                Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::GET, "/api/settings") => json_response(
            StatusCode::OK,
            json!(runtime.environment.settings_snapshot()),
        ),
        (Method::GET, "/api/settings/default-download-dir") => json_response(
            StatusCode::OK,
            json!(runtime.environment.default_download_dir()),
        ),
        // 曲库内容来自下载目录中的实际音频文件，而不是任务记录。
        (Method::GET, "/api/library") => {
            let directory = runtime.environment.default_download_dir();
            match hotdownloader_core::library::list_audio_files(directory) {
                Ok(files) => json_response(
                    StatusCode::OK,
                    json!({ "directory": directory, "files": files }),
                ),
                Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error),
            }
        }
        // 删除曲库文件：只允许删除下载目录内的音频文件。
        (Method::POST, "/api/library/delete") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<DeleteLibraryRequest>(value) {
                Ok(input) => match hotdownloader_core::library::delete_audio_files(
                    runtime.environment.default_download_dir(),
                    &input.paths,
                ) {
                    Ok(result) => {
                        // 文件确实被删掉了才触发扫描，避免空操作也打一次接口。
                        if result.deleted > 0 {
                            runtime.plugins.notify(crate::plugins::Trigger::Delete);
                        }
                        json_response(StatusCode::OK, json!(result))
                    }
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        // 修改曲库歌曲的歌名与歌手：分别替换并同步标签，成功后按插件配置触发飞牛曲库扫描。
        (Method::POST, "/api/library/rename") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<RenameLibraryRequest>(value) {
                Ok(input) => match hotdownloader_core::library::rename_audio_title(
                    runtime.environment.default_download_dir(),
                    &input.path,
                    &input.title,
                    input.artist.as_deref(),
                ) {
                    Ok(result) => {
                        // 歌名未变化（空操作）不算改名，不触发扫描。
                        if result.changed {
                            runtime.plugins.notify(crate::plugins::Trigger::Rename);
                        }
                        json_response(StatusCode::OK, json!(result))
                    }
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::PATCH, "/api/settings") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<SettingsPatch>(value) {
                Ok(patch) => match runtime.patch_settings(patch) {
                    Ok(saved) => json_response(StatusCode::OK, json!(saved)),
                    Err(SettingsPatchError::Conflict { fields, snapshot }) => json_response(
                        StatusCode::CONFLICT,
                        json!({
                            "error": "设置已被其他页面更新",
                            "fields": fields,
                            "snapshot": snapshot,
                        }),
                    ),
                    Err(SettingsPatchError::Invalid(error)) => {
                        error_response(StatusCode::BAD_REQUEST, error)
                    }
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, path) if path.starts_with("/api/music/") => {
            let action = path.trim_start_matches("/api/music/");
            match read_json(request).await {
                Ok(value) => match serde_json::from_value::<MusicRequest>(value) {
                    Ok(input) => {
                        match music::execute(
                            action,
                            input,
                            &runtime.environment.artist_separator(),
                            runtime.login_store.as_ref(),
                            runtime.netease_store.as_ref(),
                        )
                        .await
                        {
                            Ok(result) => json_response(StatusCode::OK, result),
                            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                        }
                    }
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::GET, "/api/login/status") => {
            let result = qq_login::get_login_status(runtime.login_store.as_ref()).await;
            legacy_json_result(result)
        }
        (Method::POST, "/api/login/qr") => {
            let store: Arc<dyn LoginCredentialStore> = runtime.login_store.clone();
            legacy_json_result(qq_login::create_qr_login(store).await)
        }
        (Method::POST, "/api/login/logout") => {
            match qq_login::logout(runtime.login_store.as_ref()).await {
                Ok(()) => json_response(StatusCode::OK, json!({ "ok": true })),
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::POST, "/api/login/manual") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<ManualLoginRequest>(value) {
                Ok(input) => legacy_json_result(
                    qq_login::login_with_uin_authst(
                        runtime.login_store.as_ref(),
                        input.uin,
                        input.authst,
                        input.refresh_token,
                        input.refresh_key,
                        input.access_token,
                        input.openid,
                    )
                    .await,
                ),
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/login/kugou") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Input {
                action: String,
                #[serde(default)]
                id: String,
                credentials: Option<hotdownloader_core::platforms::kugou::login::ManualCredentials>,
            }
            match read_json(request)
                .await
                .and_then(|v| serde_json::from_value::<Input>(v).map_err(|e| e.to_string()))
            {
                Ok(input) => match hotdownloader_core::platforms::kugou::login::execute(
                    &runtime.kugou_store,
                    &input.action,
                    &input.id,
                    input.credentials,
                )
                .await
                {
                    Ok(value) => json_response(StatusCode::OK, value),
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::POST, "/api/login/netease") => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Input {
                action: String,
                #[serde(default)]
                id: String,
                credentials:
                    Option<hotdownloader_core::platforms::netease::login::ManualCredentials>,
            }
            match read_json(request)
                .await
                .and_then(|v| serde_json::from_value::<Input>(v).map_err(|e| e.to_string()))
            {
                Ok(input) => match hotdownloader_core::platforms::netease::login::execute(
                    &runtime.netease_store,
                    &input.action,
                    &input.id,
                    input.credentials,
                )
                .await
                {
                    Ok(value) => json_response(StatusCode::OK, value),
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error),
            }
        }
        (Method::GET, path) if path.starts_with("/api/login/qr/") => {
            let id = path.trim_start_matches("/api/login/qr/");
            if id.is_empty() || id.contains('/') {
                error_response(StatusCode::NOT_FOUND, "未知二维码会话")
            } else {
                legacy_json_result(qq_login::check_qr_login(id.to_string()).await)
            }
        }
        (Method::GET, path) if path.starts_with("/api/login/qr-image/") => {
            let name = path.trim_start_matches("/api/login/qr-image/");
            // 只允许扫码登录的三个平台，文件名固定，避免任何路径拼接风险。
            let allowed = name
                .strip_suffix(".png")
                .is_some_and(|stem| matches!(stem, "qqmusic" | "netease" | "kugou"));
            if !allowed {
                error_response(StatusCode::NOT_FOUND, "二维码不存在")
            } else {
                match std::fs::read(runtime.data_dir.join("qr").join(name)) {
                    Ok(bytes) => Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "image/png")
                        .header("cache-control", "no-store")
                        .body(Full::new(Bytes::from(bytes)).boxed_unsync())
                        .expect("固定的二维码响应头应始终有效"),
                    Err(_) => error_response(StatusCode::NOT_FOUND, "二维码尚未生成或已过期"),
                }
            }
        }
        (Method::POST, "/api/tasks") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<CreateTaskRequest>(value) {
                Ok(input) => match service.create_download_task(input).await {
                    Ok(result) => json_response(StatusCode::OK, json!(result)),
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, "/api/tasks/remove") => match read_json(request).await {
            Ok(value) => match serde_json::from_value::<BatchRemoveRequest>(value) {
                Ok(input) => match service
                    .remove_tasks(input.task_ids, input.delete_file)
                    .await
                {
                    Ok(result) => json_response(StatusCode::OK, json!(result)),
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                },
                Err(error) => error_response(StatusCode::BAD_REQUEST, error.to_string()),
            },
            Err(error) => error_response(StatusCode::BAD_REQUEST, error),
        },
        (Method::POST, path) if path.starts_with("/api/tasks/") => {
            let parts: Vec<_> = path.trim_start_matches("/api/tasks/").split('/').collect();
            if parts.len() != 2 || parts[0].is_empty() {
                error_response(StatusCode::NOT_FOUND, "未知任务操作")
            } else {
                let id = parts[0].to_string();
                let action = parts[1];
                let result = match action {
                    "pause" => service.pause_task(id).await.map(|_| json!({ "ok": true })),
                    "resume" => service.resume_task(id).await.map(|_| json!({ "ok": true })),
                    "retry" => service
                        .retry_task(id)
                        .await
                        .map(|retried| json!({ "retried": retried })),
                    "cancel" | "remove" => {
                        let options = read_optional_json(request).await.and_then(|body| {
                            serde_json::from_value::<DeleteRequest>(body)
                                .map_err(|error| error.to_string())
                        });
                        match options {
                            Ok(options) if action == "cancel" => service
                                .cancel_task(id, options.delete_file)
                                .await
                                .map(|_| json!({ "ok": true })),
                            Ok(options) => service
                                .remove_task(id, options.delete_file)
                                .await
                                .map(|_| json!({ "ok": true })),
                            Err(error) => Err(error),
                        }
                    }
                    _ => Err("未知任务操作".into()),
                };
                match result {
                    Ok(value) => json_response(StatusCode::OK, value),
                    Err(error) => error_response(StatusCode::BAD_REQUEST, error),
                }
            }
        }
        _ => error_response(StatusCode::NOT_FOUND, "未知 API 路径"),
    };
    Ok(response)
}

/// 共享登录接口沿用现有客户端的 JSON 字符串返回值；HTTP 层将其变成 JSON 响应体。
fn legacy_json_result(result: Result<String, String>) -> Response<HttpBody> {
    match result {
        Ok(value) => match serde_json::from_str(&value) {
            Ok(value) => json_response(StatusCode::OK, value),
            Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()),
        },
        Err(error) => error_response(StatusCode::BAD_REQUEST, error),
    }
}
