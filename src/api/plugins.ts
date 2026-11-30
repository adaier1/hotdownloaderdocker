import { webRequest } from './webClient'

export type ScanMode = 'immediate' | 'delay' | 'schedule'

export interface FnMusicConfig {
    enabled: boolean
    baseUrl: string
    username: string
    /** 后端只回传是否已设置，密码本身不出服务端。 */
    hasPassword: boolean
    scanMode: ScanMode
    delaySeconds: number
    intervalMinutes: number
    scanAll: boolean
    scanOnDelete: boolean
}

export interface ScanReport {
    /** Unix 毫秒时间戳。 */
    at: number
    success: boolean
    message: string
    trigger: string
}

export interface PluginInfo {
    id: string
    name: string
    description: string
    config: FnMusicConfig
    last: ScanReport | null
}

export interface FnMusicPayload {
    enabled: boolean
    baseUrl: string
    username: string
    /** 留空表示沿用已保存的密码。 */
    password: string
    scanMode: ScanMode
    delaySeconds: number
    intervalMinutes: number
    scanAll: boolean
    scanOnDelete: boolean
}

export async function fetchPlugins(): Promise<PluginInfo[]> {
    const data = await webRequest<{ plugins: PluginInfo[] }>('/api/plugins')
    return data.plugins ?? []
}

export async function saveFnMusic(payload: FnMusicPayload): Promise<PluginInfo[]> {
    const data = await webRequest<{ plugins: PluginInfo[] }>('/api/plugins/fnmusic', {
        method: 'PUT',
        body: JSON.stringify(payload),
    })
    return data.plugins ?? []
}

export async function testFnMusic(
    payload?: FnMusicPayload,
): Promise<{ ok: boolean; message: string }> {
    return webRequest<{ ok: boolean; message: string }>('/api/plugins/fnmusic/test', {
        method: 'POST',
        body: payload ? JSON.stringify(payload) : undefined,
    })
}

export async function scanFnMusic(): Promise<ScanReport> {
    return webRequest<ScanReport>('/api/plugins/fnmusic/scan', {
        method: 'POST',
        body: '{}',
    })
}
