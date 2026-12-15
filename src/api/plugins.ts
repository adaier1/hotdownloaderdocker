import { webRequest } from './webClient'

export type ScanMode = 'immediate' | 'delay'

export interface FnMusicConfig {
    enabled: boolean
    baseUrl: string
    username: string
    /** 后端只回传是否已设置，密码本身不出服务端。 */
    hasPassword: boolean
    scanMode: ScanMode
    delaySeconds: number
    /** 独立的定时扫描开关。 */
    scheduleEnabled: boolean
    intervalMinutes: number
    /** 定时扫描多选的音乐库 guid；为空表示扫描全部音乐库。 */
    scheduleLibraryGuids: string[]
    scanAll: boolean
    /** 增量扫描指定的音乐库 guid；为空表示扫描全部音乐库。 */
    libraryGuid: string
    scanOnDelete: boolean
}

/** 飞牛音乐中的一个音乐库文件夹。 */
export interface FnMusicLibrary {
    guid: string
    name: string
    path: string
}

export interface FnMusicLibrariesResult {
    ok: boolean
    libraries: FnMusicLibrary[]
    message: string
}

export interface ScanReport {
    /** Unix 毫秒时间戳。 */
    at: number
    success: boolean
    message: string
    trigger: string
}

/** 卡片右下角的动作：飞牛触发扫描，小米读音箱。 */
export type PluginAction = 'scan' | 'sync'

/** 小米插件的卡片视图，账号细节在 `api/xiaomi.ts` 里。 */
export interface XiaomiCardConfig {
    enabled: boolean
    linked: boolean
    userId: string | null
    relinkRequired: boolean
    speakerCount: number
    lastSync: unknown
}

export interface PluginInfo {
    id: string
    name: string
    description: string
    action: PluginAction
    /** 各插件的配置结构不同，按 `id` 收窄后使用。 */
    config: FnMusicConfig | XiaomiCardConfig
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
    scheduleEnabled: boolean
    intervalMinutes: number
    scheduleLibraryGuids: string[]
    scanAll: boolean
    libraryGuid: string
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

export async function fetchFnMusicLibraries(
    payload?: FnMusicPayload,
): Promise<FnMusicLibrariesResult> {
    return webRequest<FnMusicLibrariesResult>('/api/plugins/fnmusic/libraries', {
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
