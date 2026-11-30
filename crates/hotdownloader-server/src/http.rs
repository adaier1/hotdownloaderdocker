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

/// 插件列表。目前只有一个内置插件，后续新增插件在此追加即可。
fn plugin_summary(runtime: &ServerRuntime) -> Response<HttpBody> {
    let store = runtime.plugins.fnmusic();
    json_response(
        StatusCode::OK,
        json!({
            "plugins": [{
                "id": "fnmusic",
                "name": "飞牛音乐库",
                "description": "下载、上传或删除音乐后自动触发飞牛音乐曲库扫描",
                "config": store.public_view(),
                "last": store.last(),
            }]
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
    if !authorized {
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
                Ok(_) => plugin_summary(&runtime),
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
        (Method::POST, "/api/plugins/fnmusic/scan") => {
            let report = runtime
                .plugins
                .scan_now(crate::plugins::Trigger::Manual)
                .await;
            json_response(StatusCode::OK, json!(report))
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
