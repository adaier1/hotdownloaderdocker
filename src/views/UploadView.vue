<template>
    <div class="upload-view">
        <header class="page-head rise" style="--i: 0">
            <div class="page-head-main">
                <div class="eyebrow">Upload · 上传</div>
                <div class="page-title">上传音频</div>
                <div class="page-sub">
                    把本机音频直接放进服务器下载目录，支持一次选择多个文件；同名文件会自动追加序号，不会覆盖。
                </div>
            </div>
        </header>

        <section v-if="native" class="upload-card rise" style="--i: 1">
            <n-alert type="info" title="桌面端暂不支持上传">
                该功能依赖网页版服务端的下载目录，请通过浏览器访问服务地址后使用。
            </n-alert>
        </section>

        <template v-else>
            <section class="upload-card rise" style="--i: 1">
                <div class="drop-zone" :class="{ 'is-over': dragOver }" role="button" tabindex="0"
                    @click="pickFiles" @keydown.enter.prevent="pickFiles" @keydown.space.prevent="pickFiles"
                    @dragover.prevent="dragOver = true" @dragleave.prevent="dragOver = false"
                    @drop.prevent="onDrop">
                    <div class="drop-icon">
                        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"
                            stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                            <path d="M12 16V4" />
                            <path d="m6.5 9.5 5.5-5.5 5.5 5.5" />
                            <path d="M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3" />
                        </svg>
                    </div>
                    <div class="drop-title">拖入音频文件，或点击选择</div>
                    <div class="drop-sub">
                        支持 mp3 / flac / m4a / aac / wav / ogg / opus 等常见格式，也可以上传 .lrc 歌词；加密格式需先解密
                    </div>
                </div>
                <input ref="inputRef" class="file-input" type="file" multiple :accept="ACCEPT"
                    @change="onPick" />

                <div class="upload-meta">
                    <span class="meta-label">保存到</span>
                    <code class="meta-dir">{{ targetDir || '服务端默认下载目录' }}</code>
                    <span class="meta-limit">单个文件上限 512MB</span>
                </div>
                <div class="upload-hint">
                    带标题标签的音频会按「设置 → 下载 → 文件命名规则」重命名；无标签文件保持原文件名。
                </div>
            </section>

            <section v-if="items.length > 0" class="list-card rise" style="--i: 2">
                <div class="list-head">
                    <span class="list-title">本次上传 · {{ items.length }}</span>
                    <div class="list-actions">
                        <n-button v-if="hasConflict" size="small" type="primary" @click="keepAllAsNew">
                            全部另存为
                        </n-button>
                        <n-button v-if="hasFailed" size="small" quaternary @click="retryFailed">
                            重试失败项
                        </n-button>
                        <n-button v-if="hasFinished" size="small" quaternary @click="clearFinished">
                            清除已完成
                        </n-button>
                    </div>
                </div>

                <div v-for="item in items" :key="item.id" class="upload-item">
                    <div class="item-head">
                        <div class="item-name" :title="item.file.name">{{ item.file.name }}</div>
                        <span class="item-status" :class="`is-${item.status}`">{{ statusText(item) }}</span>
                    </div>

                    <div v-if="item.status === 'uploading' || item.status === 'processing'" class="progress-track">
                        <div class="progress-bar"
                            :style="{ width: (item.status === 'processing' ? 100 : item.progress) + '%' }" />
                    </div>

                    <div v-else-if="item.status === 'conflict'" class="item-conflict">
                        <span class="conflict-text">
                            下载目录已有同名文件；可另存为 <strong>{{ item.suggested }}</strong>
                        </span>
                        <div class="conflict-actions">
                            <n-button size="tiny" type="primary" @click="keepAsNew(item)">另存为</n-button>
                            <n-button size="tiny" quaternary @click="skipItem(item)">跳过</n-button>
                        </div>
                    </div>

                    <div v-else-if="item.status === 'skipped'" class="item-note">已跳过，不会上传</div>

                    <div v-else-if="item.status === 'done' && item.result" class="item-result">
                        <div class="result-line">
                            <span class="result-name">{{ item.result.name }}</span>
                            <span class="result-size">{{ formatSize(item.result.size) }}</span>
                        </div>
                        <div v-if="item.result.note" class="item-note">{{ item.result.note }}</div>
                    </div>

                    <div v-else-if="item.status === 'error'" class="item-error">{{ item.error }}</div>
                </div>

                <div v-if="hasFinished" class="list-footer">
                    上传完成的文件已在下载目录中，<router-link to="/library" class="footer-link">去曲库查看</router-link>
                </div>
            </section>
        </template>
    </div>
</template>

<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { NAlert, NButton } from 'naive-ui'
import { isNativeRuntime } from '../api/runtimeApi'
import { uploadAudio, checkUploadNames, type UploadedFile } from '../api/upload'
import { WebRequestError } from '../api/webClient'
import { useSettingsStore } from '../stores/settingsStore'

const ACCEPT = [
    '.mp3', '.flac', '.m4a', '.aac', '.wav', '.ogg', '.opus', '.wma', '.ape', '.aiff', '.aif', '.wv',
    '.lrc',
].join(',')
const MAX_BYTES = 512 * 1024 * 1024
/** 加密容器必须先在客户端解密，前端直接拦下，避免白传一遍。 */
const ENCRYPTED_EXTENSIONS = [
    'ncm', 'mgg', 'mflac', 'qmc', 'qmc0', 'qmc2', 'qmc3', 'qmcflac', 'qmcogg', 'kgm', 'kwm',
]

type UploadStatus = 'pending' | 'checking' | 'conflict' | 'uploading' | 'processing' | 'done' | 'error' | 'skipped'

interface UploadItem {
    id: number
    file: File
    status: UploadStatus
    progress: number
    /** 冲突时用户选择「另存为」的目标文件名。 */
    targetName?: string
    /** 服务端给出的不冲突候选名。 */
    suggested?: string
    result?: UploadedFile
    error?: string
}

const native = isNativeRuntime()
const settingsStore = useSettingsStore()
const targetDir = computed(() => settingsStore.settings.downloadDir)

const items = ref<UploadItem[]>([])
const dragOver = ref(false)
const inputRef = ref<HTMLInputElement | null>(null)
let nextId = 1
let running = false

const hasFinished = computed(() => items.value.some((item) => item.status === 'done'))
const hasFailed = computed(() => items.value.some((item) => item.status === 'error'))
const hasConflict = computed(() => items.value.some((item) => item.status === 'conflict'))

function pickFiles() {
    inputRef.value?.click()
}

function onPick(event: Event) {
    const input = event.target as HTMLInputElement
    if (input.files) addFiles(input.files)
    // 允许连续选择同一个文件时仍触发 change。
    input.value = ''
}

function onDrop(event: DragEvent) {
    dragOver.value = false
    if (event.dataTransfer?.files) addFiles(event.dataTransfer.files)
}

function addFiles(files: FileList | File[]) {
    const added: UploadItem[] = []
    for (const file of Array.from(files)) {
        const extension = file.name.split('.').pop()?.toLowerCase() ?? ''
        if (ENCRYPTED_EXTENSIONS.includes(extension)) {
            items.value.push({
                id: nextId++,
                file,
                status: 'error',
                progress: 0,
                error: '加密格式不支持上传，请先解密为普通音频',
            })
            continue
        }
        if (file.size === 0) {
            const item: UploadItem = { id: nextId++, file, status: 'error', progress: 0, error: '文件为空' }
            items.value.push(item)
            continue
        }
        if (file.size > MAX_BYTES) {
            const item: UploadItem = { id: nextId++, file, status: 'error', progress: 0, error: '超过 512MB 上限' }
            items.value.push(item)
            continue
        }
        const item: UploadItem = { id: nextId++, file, status: 'pending', progress: 0 }
        items.value.push(item)
        added.push(item)
    }
    if (added.length > 0) void checkConflicts(added)
    else void drain()
}

/**
 * 先向服务端确认下载目录里是否已有同名文件，再决定是否上传。
 * 检查接口不可用时退回原行为：照常上传，落盘时自动避让重名。
 */
async function checkConflicts(targets: UploadItem[]) {
    for (const item of targets) {
        if (item.status === 'pending') item.status = 'checking'
    }
    try {
        const results = await checkUploadNames(targets.map((item) => item.file.name))
        for (const item of targets) {
            if (item.status !== 'checking') continue
            const result = results.find((value) => value.name === item.file.name)
            if (result?.exists) {
                item.status = 'conflict'
                item.suggested = result.suggested ?? item.file.name
            } else {
                item.status = 'pending'
            }
        }
    } catch {
        for (const item of targets) {
            if (item.status === 'checking') item.status = 'pending'
        }
    }
    void drain()
}

/** 冲突项按服务端建议的名字上传，落盘时再确认一次，避免并发覆盖。 */
function keepAsNew(item: UploadItem) {
    item.targetName = item.suggested ?? item.file.name
    item.status = 'pending'
    void drain()
}

function keepAllAsNew() {
    for (const item of items.value) {
        if (item.status === 'conflict') keepAsNew(item)
    }
}

function skipItem(item: UploadItem) {
    item.status = 'skipped'
}

async function drain() {
    if (running) return
    running = true
    try {
        for (;;) {
            const item = items.value.find((value) => value.status === 'pending')
            if (!item) break
            item.status = 'uploading'
            item.progress = 0
            try {
                item.result = await uploadAudio(item.file, {
                    name: item.targetName,
                    onProgress: (percent) => {
                        item.progress = percent
                    },
                    onProcessing: () => {
                        item.status = 'processing'
                    },
                })
                item.progress = 100
                item.status = 'done'
            } catch (error) {
                item.status = 'error'
                item.error = error instanceof Error ? error.message : String(error)
                // 凭据失效后继续上传只会连续报错，直接停下等用户重新登录。
                if (error instanceof WebRequestError && error.status === 401) {
                    for (const rest of items.value) {
                        if (rest.status === 'pending') {
                            rest.status = 'error'
                            rest.error = '登录状态已失效，请重新登录后重试'
                        }
                    }
                    break
                }
            }
        }
    } finally {
        running = false
    }
}

function retryFailed() {
    for (const item of items.value) {
        if (item.status === 'error' && !item.error?.includes('超过')) {
            item.status = 'pending'
            item.error = undefined
        }
    }
    void drain()
}

function clearFinished() {
    items.value = items.value.filter((item) => item.status !== 'done' && item.status !== 'skipped')
}

function statusText(item: UploadItem): string {
    switch (item.status) {
        case 'checking':
            return '检查重名'
        case 'conflict':
            return '名称已存在'
        case 'pending':
            return '等待上传'
        case 'uploading':
            return `上传中 ${item.progress}%`
        case 'processing':
            return '服务端保存中'
        case 'done':
            return '已完成'
        case 'skipped':
            return '已跳过'
        default:
            return '失败'
    }
}

function formatSize(bytes: number): string {
    if (bytes >= 1024 * 1024) return `${(bytes / 1024 / 1024).toFixed(1)} MB`
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(0)} KB`
    return `${bytes} B`
}

onMounted(() => {
    if (!native && !settingsStore.settings.downloadDir) {
        void settingsStore.loadSettings()
    }
})
</script>

<style scoped>
.upload-view {
    display: flex;
    flex-direction: column;
    gap: 18px;
}

.upload-card,
.list-card {
    padding: 20px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
}

.drop-zone {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: center;
    justify-content: center;
    padding: 36px 20px;
    text-align: center;
    background: var(--bg);
    border: 1.5px dashed var(--border);
    border-radius: var(--radius-md);
    cursor: pointer;
    transition: border-color 0.15s ease, background-color 0.15s ease;
}

.drop-zone:hover,
.drop-zone.is-over {
    background: color-mix(in srgb, var(--accent) 6%, transparent);
    border-color: var(--accent);
}

.drop-zone:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
}

.drop-icon {
    width: 34px;
    height: 34px;
    color: var(--accent);
}

.drop-icon svg {
    width: 100%;
    height: 100%;
}

.drop-title {
    font-size: 15px;
    font-weight: 600;
    color: var(--text);
}

.drop-sub {
    max-width: 520px;
    font-size: 12.5px;
    line-height: 1.6;
    color: var(--text-secondary);
}

.file-input {
    display: none;
}

.upload-meta {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 10px;
    align-items: center;
    margin-top: 14px;
    font-size: 12.5px;
    color: var(--text-secondary);
}

.meta-label {
    color: var(--text-tertiary, var(--text-secondary));
}

.meta-dir {
    max-width: 100%;
    overflow: hidden;
    padding: 2px 6px;
    font-size: 12px;
    text-overflow: ellipsis;
    white-space: nowrap;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
}

.meta-limit {
    margin-inline-start: auto;
}

.upload-hint {
    margin-top: 8px;
    font-size: 12px;
    line-height: 1.6;
    color: var(--text-tertiary, var(--text-secondary));
}

.list-head {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 12px;
}

.list-title {
    font-size: 13px;
    font-weight: 600;
    color: var(--text);
}

.list-actions {
    display: flex;
    gap: 6px;
}

.upload-item {
    padding: 12px 0;
    border-top: 1px solid var(--border);
}

.upload-item:first-of-type {
    border-top: none;
}

.item-head {
    display: flex;
    gap: 10px;
    align-items: center;
    justify-content: space-between;
}

.item-name {
    overflow: hidden;
    font-size: 13.5px;
    color: var(--text);
    text-overflow: ellipsis;
    white-space: nowrap;
}

.item-status {
    flex-shrink: 0;
    padding: 1px 8px;
    font-size: 11.5px;
    background: var(--bg);
    border-radius: 999px;
    color: var(--text-secondary);
}

.item-status.is-done {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 12%, transparent);
}

.item-status.is-error {
    color: var(--danger, #d03050);
    background: color-mix(in srgb, var(--danger, #d03050) 12%, transparent);
}

.progress-track {
    height: 4px;
    margin-top: 10px;
    overflow: hidden;
    background: var(--bg);
    border-radius: 999px;
}

.progress-bar {
    height: 100%;
    background: var(--accent);
    border-radius: inherit;
    transition: width 0.2s ease;
}

.item-result {
    margin-top: 8px;
    font-size: 12.5px;
    color: var(--text-secondary);
}

.result-line {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
}

.result-name {
    color: var(--text);
}

.item-note {
    margin-top: 4px;
    color: var(--text-tertiary, var(--text-secondary));
}

.item-conflict {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    justify-content: space-between;
    padding: 8px 10px;
    margin-top: 8px;
    font-size: 12.5px;
    color: var(--text-secondary);
    background: color-mix(in srgb, #d89614 10%, transparent);
    border: 1px solid color-mix(in srgb, #d89614 30%, transparent);
    border-radius: 8px;
}

.conflict-text strong {
    font-weight: 600;
    color: var(--text);
    word-break: break-all;
}

.conflict-actions {
    display: flex;
    flex-shrink: 0;
    gap: 6px;
}

.item-error {
    margin-top: 8px;
    font-size: 12.5px;
    line-height: 1.6;
    color: var(--danger, #d03050);
}

.list-footer {
    padding-top: 12px;
    margin-top: 4px;
    font-size: 12.5px;
    color: var(--text-secondary);
    border-top: 1px solid var(--border);
}

.footer-link {
    color: var(--accent);
    text-decoration: none;
}
</style>
