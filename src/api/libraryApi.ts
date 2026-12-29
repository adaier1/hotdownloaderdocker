import { invoke, isTauri } from '@tauri-apps/api/core'
import { webRequest } from './webClient'

/** 下载目录中的单个音频文件；字段与 Rust `AudioFileEntry` 对应。 */
export interface AudioFileEntry {
    /** 文件名（含扩展名）。 */
    name: string
    /** 文件绝对路径。 */
    path: string
    /** 文件字节大小。 */
    size: number
    /** 小写扩展名，不含点。 */
    extension: string
}

export interface LibraryResponse {
    /** 实际扫描的下载目录。 */
    directory: string
    files: AudioFileEntry[]
}

export interface DeleteFailure {
    path: string
    error: string
}

export interface DeleteResult {
    deleted: number
    failed: DeleteFailure[]
}

/** 修改歌名与歌手的结果；字段与 Rust `RenameResult` 对应（条目字段平铺在顶层）。 */
export interface RenameResult extends AudioFileEntry {
    /** 文件名是否真的发生了变化；歌名与歌手都未变时为 false。 */
    changed: boolean
    /** 文件已改名但内嵌歌名/歌手标签未能同步时的警告说明。 */
    warning?: string
}

/**
 * 列出下载目录中的音频文件（曲库数据源）。
 *
 * 独立服务由 Rust 决定下载目录；桌面端由调用方传入当前设置中的目录。
 */
export async function fetchLibrary(directory?: string): Promise<LibraryResponse> {
    if (isTauri()) {
        const target = directory ?? ''
        const files = await invoke<AudioFileEntry[]>('list_audio_files', { directory: target })
        return { directory: target, files }
    }
    return webRequest<LibraryResponse>('/api/library')
}

/** 删除下载目录中指定的音频文件。 */
export async function deleteLibraryFiles(paths: string[], directory?: string): Promise<DeleteResult> {
    if (isTauri()) {
        return invoke<DeleteResult>('delete_audio_files', { directory: directory ?? '', paths })
    }
    return webRequest<DeleteResult>('/api/library/delete', {
        method: 'POST',
        body: JSON.stringify({ paths }),
    })
}

/**
 * 修改曲库音频的歌名与歌手：服务端按 ` - ` 替换前两段并同步歌名/歌手标签，
 * 其余后缀与扩展名保持不变；网页端改名成功后由服务端按插件配置触发飞牛曲库扫描。
 * `artist` 传 undefined 时保持原歌手片段（兼容旧调用）。
 */
export async function renameLibrarySong(
    path: string,
    title: string,
    artist: string | undefined,
    directory?: string,
): Promise<RenameResult> {
    if (isTauri()) {
        const payload: Record<string, unknown> = { directory: directory ?? '', path, title }
        if (artist !== undefined) payload.artist = artist
        return invoke<RenameResult>('rename_audio_title', payload)
    }
    const body: Record<string, unknown> = { path, title }
    if (artist !== undefined) body.artist = artist
    return webRequest<RenameResult>('/api/library/rename', {
        method: 'POST',
        body: JSON.stringify(body),
    })
}
