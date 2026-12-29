import { invoke, isTauri } from '@tauri-apps/api/core'
import { webRequest } from './webClient'

/** 单个视频平台的凭据摘要：只含长度、Cookie 键名与请求头名称，绝不含值。 */
export interface VideoPlatformAuthStatus {
    platform: string
    name: string
    configured: boolean
    cookieLength: number
    cookieKeys: string
    headerNames: string[]
    /** 未配置时使用的默认请求头预设（多行 Name: Value）。 */
    defaultHeaders: string
}

/** 所有视频平台的凭据状态摘要。 */
export interface VideoAuthStatus {
    configured: boolean
    platforms: VideoPlatformAuthStatus[]
}

const native = isTauri()

export async function getVideoAuthStatus(): Promise<VideoAuthStatus> {
    if (native) {
        return invoke<VideoAuthStatus>('get_video_auth_status')
    }
    return webRequest<VideoAuthStatus>('/api/video-auth')
}

/**
 * 保存单个平台的 Cookie / 请求头；未传入的字段（undefined）保持原值。
 */
export async function saveVideoAuth(
    platform: string,
    cookie: string | undefined,
    headersText: string | undefined,
): Promise<VideoAuthStatus> {
    if (native) {
        const payload: Record<string, unknown> = { platform }
        if (cookie !== undefined) payload.cookie = cookie
        if (headersText !== undefined) payload.headersText = headersText
        return invoke<VideoAuthStatus>('save_video_auth', payload)
    }
    const body: Record<string, unknown> = { platform }
    if (cookie !== undefined) body.cookie = cookie
    if (headersText !== undefined) body.headers = headersText
    return webRequest<VideoAuthStatus>('/api/video-auth', {
        method: 'POST',
        body: JSON.stringify(body),
    })
}

/** 清除指定平台的凭据；不传 platform 时清除全部平台。 */
export async function clearVideoAuth(platform?: string): Promise<void> {
    if (native) {
        await invoke('clear_video_auth', platform === undefined ? {} : { platform })
        return
    }
    const query = platform === undefined ? '' : `?platform=${encodeURIComponent(platform)}`
    await webRequest(`/api/video-auth${query}`, { method: 'DELETE' })
}
