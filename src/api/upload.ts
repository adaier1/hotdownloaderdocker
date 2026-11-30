import { webHeaders, webRequest, WebRequestError, webSession } from './webClient'

export interface UploadedFile {
    name: string
    path: string
    size: number
    format: string
    /** 加密容器等需要提醒用户的说明。 */
    note: string | null
}

export interface NameCheck {
    name: string
    exists?: boolean
    suggested?: string
    error?: string
}

export interface UploadOptions {
    /** 另存为时使用的文件名，缺省用浏览器提供的文件名。 */
    name?: string
    onProgress?: (percent: number) => void
    /** 字节发送完毕后，服务端还要落盘。 */
    onProcessing?: () => void
    signal?: AbortSignal
}

/** 上传前批量检查下载目录里的同名文件，避免传完才发现重名。 */
export async function checkUploadNames(names: string[]): Promise<NameCheck[]> {
    if (names.length === 0) return []
    const body = await webRequest<{ items: NameCheck[] }>('/api/upload/check', {
        method: 'POST',
        body: JSON.stringify({ names }),
    })
    return body.items ?? []
}

/**
 * 直接把文件字节作为请求体发送，文件名走查询参数。
 * 相比 multipart 少一层解析，服务端可以流式写入下载目录。
 */
export function uploadAudio(file: File, options: UploadOptions = {}): Promise<UploadedFile> {
    return new Promise((resolve, reject) => {
        const params = new URLSearchParams({ name: options.name ?? file.name })

        const request = new XMLHttpRequest()
        request.open('POST', `/api/upload?${params.toString()}`)
        request.responseType = 'text'
        request.setRequestHeader('Content-Type', 'application/octet-stream')
        for (const [key, value] of Object.entries(webHeaders() as Record<string, string>)) {
            request.setRequestHeader(key, value)
        }

        request.upload.onprogress = (event) => {
            if (!event.lengthComputable || event.total === 0) return
            options.onProgress?.(Math.min(100, Math.round((event.loaded / event.total) * 100)))
        }
        request.upload.onload = () => options.onProcessing?.()
        request.onerror = () => reject(new WebRequestError('网络错误，上传失败', 0, null))
        request.onabort = () => reject(new DOMException('上传已取消', 'AbortError'))
        request.onload = () => {
            let body: { file?: UploadedFile; error?: string } | null = null
            try {
                body = request.responseText ? JSON.parse(request.responseText) : null
            } catch {
                body = null
            }
            if (request.status === 401) {
                webSession.authorized = false
                reject(new WebRequestError('访问凭据无效或已失效', 401, body))
                return
            }
            if (request.status < 200 || request.status >= 300) {
                reject(
                    new WebRequestError(
                        body?.error ?? `上传失败：HTTP ${request.status}`,
                        request.status,
                        body,
                    ),
                )
                return
            }
            if (!body?.file) {
                reject(new WebRequestError('服务端返回缺少文件信息', request.status, body))
                return
            }
            resolve(body.file)
        }

        options.signal?.addEventListener('abort', () => request.abort(), { once: true })
        request.send(file)
    })
}
