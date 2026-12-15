import { webRequest } from './webClient'

/** 音箱模式：不接入 / 观察（只读）/ 接管（可推送与打断）。 */
export type SpeakerMode = 'off' | 'observe' | 'takeover'

export interface XiaomiSpeaker {
    deviceId: string
    name: string
    alias: string
    /** 后端算好的显示名：优先用户起的别名。 */
    displayName: string
    model: string
    hardware: string
    online: boolean
    mode: SpeakerMode
}

/** 扫码登录的状态机：pending → confirming → linked，或 expired / failed。 */
export type XiaomiQrState = 'pending' | 'confirming' | 'linked' | 'expired' | 'failed'

export interface XiaomiQr {
    id: string
    state: XiaomiQrState
    /** Unix 毫秒时间戳。 */
    expiresAt: number
    hasImage: boolean
    /** 二维码图片的 data URL：访问凭据走请求头，`<img src>` 带不上，只能内联。 */
    imageDataUrl: string
    error: string
}

export interface XiaomiSyncReport {
    at: number
    outcome: 'ok' | 'empty' | 'relinkRequired' | 'error'
    count: number
    variant: string
    error: string
    errorKind: string
}

export interface XiaomiAccount {
    linked: boolean
    /** 已打码，例如 `12****90`。 */
    userId?: string
    linkedAt?: number
    tokenObtainedAt?: number
    relinkRequired?: boolean
    lastSync?: XiaomiSyncReport | null
}

export interface XiaomiState {
    account: XiaomiAccount
    qr: XiaomiQr | null
    speakers: XiaomiSpeaker[]
    lastSync: XiaomiSyncReport | null
    /** 听歌识别状态，随主状态一起下发。 */
    listening?: ListeningView
    /** 当前播放队列（歌单点播）；没有时为 null。 */
    queue?: QueueState | null
    /** 服务端解析出的音箱推流地址（局域网地址，不跟随网页 / FRP 访问地址）。 */
    streamBase?: string | null
}

/** 播放队列中的一首歌。 */
export interface QueueTrackInfo {
    guid: string
    title: string
    artist: string
    album: string
    durationMs: number
    format: string
}

/** 小米音响当前的歌单播放队列。 */
export interface QueueState {
    active: boolean
    playlistGuid: string
    playlistName: string
    deviceId: string
    index: number
    total: number
    tracks: QueueTrackInfo[]
}

/** 飞牛音乐里的一个歌单。 */
export interface FnPlaylistInfo {
    guid: string
    name: string
    trackCount: number
}

export interface FnPlaylistsResult {
    ok: boolean
    message: string
    total: number
    playlists: FnPlaylistInfo[]
}

export async function fetchXiaomiPlaylists(): Promise<FnPlaylistsResult> {
    return webRequest<FnPlaylistsResult>('/api/plugins/xiaomi/playlists')
}

export async function fetchXiaomiQueue(): Promise<QueueState | null> {
    const data = await webRequest<{ queue: QueueState | null }>('/api/plugins/xiaomi/queue')
    return data.queue ?? null
}

export interface PlaylistPlayResult {
    ok: boolean
    message: string
    report: PlayReport | null
    queue: QueueState | null
}

export async function playPlaylist(playlistGuid: string, deviceId?: string): Promise<PlaylistPlayResult> {
    return webRequest<PlaylistPlayResult>('/api/plugins/xiaomi/playlist', {
        method: 'POST',
        body: JSON.stringify({ playlistGuid, deviceId: deviceId ?? '' }),
    })
}

export type QueueAction = 'next' | 'previous' | 'stop'

export async function controlQueue(action: QueueAction, deviceId?: string): Promise<PlaylistPlayResult> {
    return webRequest<PlaylistPlayResult>('/api/plugins/xiaomi/queue/control', {
        method: 'POST',
        body: JSON.stringify({ action, deviceId: deviceId ?? '' }),
    })
}

export async function fetchXiaomi(): Promise<XiaomiState> {
    return webRequest<XiaomiState>('/api/plugins/xiaomi')
}

export interface StartQrResult {
    ok: boolean
    message?: string
    qr?: XiaomiQr
}

export async function startXiaomiQr(): Promise<StartQrResult> {
    return webRequest<StartQrResult>('/api/plugins/xiaomi/qr', {
        method: 'POST',
        body: '{}',
    })
}

export async function fetchXiaomiQr(): Promise<XiaomiQr | null> {
    const data = await webRequest<{ qr: XiaomiQr | null }>('/api/plugins/xiaomi/qr')
    return data.qr ?? null
}

export async function cancelXiaomiQr(): Promise<void> {
    await webRequest<{ ok: boolean }>('/api/plugins/xiaomi/qr/cancel', {
        method: 'POST',
        body: '{}',
    })
}

export async function syncXiaomi(): Promise<XiaomiSyncReport> {
    return webRequest<XiaomiSyncReport>('/api/plugins/xiaomi/sync', {
        method: 'POST',
        body: '{}',
    })
}

export async function unlinkXiaomi(): Promise<void> {
    await webRequest<unknown>('/api/plugins/xiaomi', { method: 'DELETE' })
}

export async function setSpeakerMode(
    deviceId: string,
    mode: SpeakerMode,
): Promise<XiaomiState> {
    return webRequest<XiaomiState>(`/api/plugins/xiaomi/speakers/${encodeURIComponent(deviceId)}`, {
        method: 'PUT',
        body: JSON.stringify({ mode }),
    })
}

/** 听歌识别：多久读一次、什么时候放慢、被限流时怎么退避、几点睡觉。 */
export interface ListeningSettings {
    enabled: boolean
    intervalSecs: number
    idleSlowdown: boolean
    /** 多久没有新内容才放慢（秒）。 */
    idleAfterSecs: number
    /** 放慢后的读取间隔（秒）。 */
    idleIntervalSecs: number
    respectRateLimit: boolean
    backoffSecs: number
    limit: number
    /** 睡眠停止：时段内完全不发请求。 */
    sleepEnabled: boolean
    /** `HH:MM`，大于结束时间表示跨零点。 */
    sleepStart: string
    sleepEnd: string
}

export interface ListeningState {
    enabled: boolean
    /** 是否正处在睡眠时段。 */
    sleeping: boolean
    /** 睡眠结束的时间点，Unix 毫秒。 */
    sleepUntil: number
    lastAt: number
    nextAt: number
    backoffUntil: number
    lastError: string
    reads: number
    heard: number
    /** 本轮「安静」从何时开始，Unix 毫秒；0 表示刚读到过新内容。 */
    idleSince: number
}

/** 一句口令被识别成的意图。 */
export interface HeardIntent {
    kind: 'song' | 'artist' | 'random' | 'playlist' | 'control' | 'none'
    title?: string
    artist?: string
    control?: string
}

/** 音箱听到的一句话。 */
export interface HeardRecord {
    deviceId: string
    deviceName: string
    /** 小米记录的识别时间，Unix 毫秒。 */
    at: number
    query: string
    answer: string
    /** 小爱是否真的开始放音频。 */
    audio: boolean
    /** 这句话被识别成什么；不是点歌指令时没有这个字段。 */
    intent?: HeardIntent
    /** 这一句最后由我们接管播放（走本地曲库），而不是小爱自己放。 */
    playedByUs: boolean
    /** 这一句想点歌，但曲库里没有匹配的歌，最终由小爱处理。 */
    libraryMissed: boolean
}

/** 点歌闭环里的一步。 */
export interface PlayStep {
    name: string
    ok: boolean
    ms: number
    detail: string
}

export interface PlayReport {
    ok: boolean
    message: string
    file: string
    url: string
    totalMs: number
    steps: PlayStep[]
}

/** 手动点歌：关键词可以是歌名、歌手或「歌手 歌名」。 */
export async function playSong(keyword: string, deviceId?: string): Promise<PlayReport> {
    return webRequest<PlayReport>('/api/plugins/xiaomi/play', {
        method: 'POST',
        body: JSON.stringify({ keyword, deviceId: deviceId ?? '' }),
    })
}

export async function lastPlay(): Promise<PlayReport | null> {
    return webRequest<PlayReport | null>('/api/plugins/xiaomi/play')
}

export interface ListeningView {
    settings: ListeningSettings
    state: ListeningState
    records: HeardRecord[]
}

/** 飞牛音乐曲库中的一首歌，供小米音响面板的「曲库」页展示。 */
export interface FnTrackInfo {
    guid: string
    title: string
    artist: string
    album: string
    durationMs: number
    format: string
}

export interface FnTracksResult {
    ok: boolean
    message: string
    /** 当前筛选条件下的匹配总数（服务端可能只返回前 limit 首）。 */
    total: number
    tracks: FnTrackInfo[]
}

/** 读取飞牛音乐曲库曲目；`keyword` 为空返回全部（最多前 500 首）。 */
export async function fetchXiaomiTracks(keyword = ''): Promise<FnTracksResult> {
    const params = new URLSearchParams({ limit: '500' })
    if (keyword.trim()) params.set('q', keyword.trim())
    return webRequest<FnTracksResult>(`/api/plugins/xiaomi/tracks?${params.toString()}`)
}

export async function fetchListening(): Promise<ListeningView> {
    return webRequest<ListeningView>('/api/plugins/xiaomi/listening')
}

export async function saveListening(
    settings: ListeningSettings,
): Promise<ListeningSettings> {
    return webRequest<ListeningSettings>('/api/plugins/xiaomi/polling', {
        method: 'PUT',
        body: JSON.stringify(settings),
    })
}

export async function readHeardNow(): Promise<{ ok: boolean; message?: string; records?: HeardRecord[] }> {
    return webRequest<{ ok: boolean; message?: string; records?: HeardRecord[] }>(
        '/api/plugins/xiaomi/heard/read',
        { method: 'POST', body: '{}' },
    )
}
