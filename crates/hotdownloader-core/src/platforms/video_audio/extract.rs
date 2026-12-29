//! 从视频流中抽取纯音频（仅当平台未提供独立音频流时使用）。
//!
//! 优先使用用户配置的 ffmpeg 路径，其次是环境变量 `HOTDOWNLOADER_FFMPEG` /
//! `FFMPEG_PATH`，最后在 `PATH` 中查找。抽取成功后删除临时视频文件，
//! 最终只保留 `.m4a` 音频。

use std::path::{Path, PathBuf};

use tokio::process::Command;

use crate::download::filename;

/// 定位可用的 ffmpeg 可执行文件。
pub fn find_ffmpeg(configured: Option<&str>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(path));
    }
    for key in ["HOTDOWNLOADER_FFMPEG", "FFMPEG_PATH"] {
        if let Ok(path) = std::env::var(key) {
            if !path.trim().is_empty() {
                candidates.push(PathBuf::from(path.trim()));
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        for dir in std::env::split_paths(&paths) {
            candidates.push(dir.join(exe));
        }
    }
    candidates.into_iter().find(|path| {
        path.is_file() && is_executable(path)
    })
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

/// 抽取 `video_path` 的音轨为同目录 `.m4a`，成功时返回新的音频文件路径。
pub async fn extract_audio(
    task_id: &str,
    video_path: &str,
    configured: Option<&str>,
) -> Result<String, String> {
    let ffmpeg = find_ffmpeg(configured).ok_or_else(|| {
        "未找到 ffmpeg：从视频中提取音频需要安装 ffmpeg，或在设置中填写 ffmpeg 路径".to_string()
    })?;
    let source = Path::new(video_path);
    if !source.is_file() {
        return Err("视频文件不存在，无法提取音频".into());
    }
    let target = audio_target(video_path)?;

    let output = Command::new(&ffmpeg)
        .arg("-y")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(video_path)
        .arg("-vn")
        .arg("-map")
        .arg("0:a:0")
        .arg("-c:a")
        .arg("aac")
        .arg("-b:a")
        .arg("192k")
        .arg(&target)
        .output()
        .await
        .map_err(|error| format!("调用 ffmpeg 失败: {error}"))?;

    if !output.status.success() {
        let _ = tokio::fs::remove_file(&target).await;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = stderr.trim().lines().last().unwrap_or("未知错误");
        return Err(format!("提取视频音频失败: {reason}"));
    }
    if !Path::new(&target).is_file() {
        return Err("ffmpeg 未生成音频文件".into());
    }
    // 删除临时视频，确保最终落盘只有音频。
    if let Err(error) = tokio::fs::remove_file(source).await {
        log::warn!("任务 {task_id} 删除临时视频失败: {error}");
    }
    log::info!("任务 {task_id} 已提取音频: {}", target);
    Ok(target)
}

/// 计算不与现有文件冲突的 `.m4a` 目标路径。
pub fn audio_target(video_path: &str) -> Result<String, String> {
    let path = Path::new(video_path);
    let candidate = path.with_extension("m4a").to_string_lossy().into_owned();
    if !Path::new(&candidate).exists() {
        return Ok(candidate);
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("音频");
    for number in 1..1000 {
        let name = filename::bounded_filename(
            &format!("{stem} ({number})"),
            "m4a",
            "",
            crate::download::path::filename_unit_budget(parent, false)?,
        )?;
        let numbered = parent.join(name).to_string_lossy().into_owned();
        if !Path::new(&numbered).exists() {
            return Ok(numbered);
        }
    }
    Err("音频文件名冲突过多，无法保存".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_ffmpeg_from_explicit_path_only_when_file_exists() {
        assert!(find_ffmpeg(Some("C:\\definitely-not-a-real-ffmpeg.exe")).is_none());
        assert!(find_ffmpeg(Some(std::env::current_exe().unwrap().to_str().unwrap())).is_some());
    }

    #[test]
    fn audio_target_switches_extension_to_m4a() {
        let dir = std::env::temp_dir().join(format!("hd-audio-target-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("clip.mp4");
        assert_eq!(
            audio_target(video.to_str().unwrap()).unwrap(),
            dir.join("clip.m4a").to_string_lossy()
        );
        std::fs::write(dir.join("clip.m4a"), b"x").unwrap();
        assert_eq!(
            audio_target(video.to_str().unwrap()).unwrap(),
            dir.join("clip (1).m4a").to_string_lossy()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires ffmpeg; set HOTDOWNLOADER_FFMPEG to a binary"]
    async fn extracts_audio_from_video_and_removes_source() {
        let Some(ffmpeg) = find_ffmpeg(None) else {
            eprintln!("ffmpeg not found, skipping");
            return;
        };
        let dir = std::env::temp_dir().join(format!("hd-extract-{:x}", rand::random::<u64>()));
        std::fs::create_dir_all(&dir).unwrap();
        let source = dir.join("sample.mp4");
        let status = std::process::Command::new(&ffmpeg)
            .args(["-y", "-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "sine=frequency=440:duration=1", "-f", "lavfi", "-i", "color=c=black:s=64x64:d=1", "-shortest", "-c:v", "libx264", "-c:a", "aac", source.to_str().unwrap()])
            .status()
            .unwrap();
        assert!(status.success(), "生成测试视频失败");

        let audio = extract_audio("test", source.to_str().unwrap(), None)
            .await
            .unwrap();
        assert!(audio.ends_with("sample.m4a"), "{audio}");
        assert!(Path::new(&audio).is_file());
        assert!(!source.exists(), "临时视频应被删除");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
