//! Tauri 收尾适配器：共享核心决定获取和写入内容，这里只桥接 Android SAF。

use std::path::Path;

use futures_util::future::BoxFuture;
use hotdownloader_core::adapters::local::postprocess::{write_audio_metadata, write_local_lrc};
use hotdownloader_core::download::ports::{
    DownloadPostprocessor, DownloadProgressSink, PostprocessRequest,
};
use hotdownloader_core::download::postprocess::prepare_assets;
use tauri::AppHandle;

use crate::download::task_lrc::write_saf_lrc_file;
use crate::download::task_metadata::write_saf_metadata;

pub struct TauriDownloadPostprocessor {
    app: AppHandle,
}

impl TauriDownloadPostprocessor {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl DownloadPostprocessor for TauriDownloadPostprocessor {
    fn process<'a>(
        &'a self,
        request: PostprocessRequest<'a>,
        progress_sink: &'a dyn DownloadProgressSink,
    ) -> BoxFuture<'a, Result<Vec<String>, String>> {
        Box::pin(async move {
            let context = request.context;
            let config = request.config;
            let assets = prepare_assets(context, config).await?;
            // 与本地实现一致：返回本次写出的旁挂文件路径，供任务记录展示。
            let mut paths = Vec::new();

            if config.write_metadata {
                if request.is_saf {
                    // SAF 需要应用持有的目录权限；标签内容及编码规则仍由核心写入。
                    write_saf_metadata(
                        &self.app,
                        progress_sink,
                        context,
                        request.audio_path,
                        request.saf_file_uri,
                        &assets,
                    );
                } else if let Err(error) =
                    write_audio_metadata(Path::new(request.audio_path), context, &assets)
                {
                    log::warn!("任务 {} 写入 metadata 失败: {error}", context.task_id);
                    progress_sink.metadata_error(&context.task_id, &error);
                }
            }

            if let Some(lyrics) = assets.sidecar_lyrics.as_deref() {
                if request.is_saf {
                    if let Some(path) = write_saf_lrc_file(
                        &self.app,
                        lyrics,
                        request.audio_path,
                        request.saf_folder_uri.map(str::to_string),
                    )
                    .await
                    {
                        paths.push(path);
                    }
                } else if let Some(path) = write_local_lrc(request.audio_path, lyrics) {
                    paths.push(path);
                }
            }
            Ok(paths)
        })
    }
}
