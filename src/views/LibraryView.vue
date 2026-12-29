<template>
    <div class="library-view">
        <header class="page-head rise" style="--i: 0">
            <div class="page-head-main">
                <div class="eyebrow">Library · 曲库</div>
                <div class="page-title">曲库</div>
                <div class="page-sub">下载目录中已落盘的每一首 · 共 {{ store.files.length }} 首 · {{ formatFileSize(store.totalSize) }}</div>
            </div>
            <div class="page-head-actions">
                <button class="btn-line danger" type="button" :disabled="selected.length === 0" @click="batchDelete">
                    批量删除{{ selected.length > 0 ? `（${selected.length}）` : '' }}
                </button>
                <button class="btn-line" type="button" :disabled="store.loading" @click="reload">
                    <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M21 12a9 9 0 1 1-2.6-6.4M21 3v6h-6" />
                    </svg>
                    {{ store.loading ? '读取中…' : '刷新' }}
                </button>
            </div>
        </header>

        <div class="dir-bar rise" style="--i: 1">
            <span class="dir-label">DOWNLOAD DIR</span>
            <span class="dir-path" :title="store.directory || '未知'">{{ store.directory || '未知' }}</span>
        </div>

        <div v-if="store.error" class="state-error">
            读取曲库失败：{{ store.error }}
        </div>

        <div class="card rise" style="--i: 2">
            <div class="toolbar">
                <n-checkbox :checked="allSelected" :indeterminate="someSelected" @update:checked="toggleAll">
                    全选
                </n-checkbox>
                <input v-model="keyword" class="input" type="text" placeholder="在曲库中筛选歌曲名或歌手" />
                <span class="count-text">{{ filtered.length }} / {{ store.files.length }}</span>
            </div>

            <div class="table-wrap">
                <table>
                    <colgroup>
                        <col style="width: 44px" />
                        <col style="width: 55%" />
                        <col style="width: 12%" />
                        <col style="width: 16%" />
                        <col style="width: 17%" />
                    </colgroup>
                    <thead>
                        <tr>
                            <th></th>
                            <th>歌曲信息</th>
                            <th>音质</th>
                            <th>文件大小</th>
                            <th>操作</th>
                        </tr>
                    </thead>
                    <tbody>
                        <tr v-for="file in filtered" :key="file.path">
                            <td>
                                <n-checkbox :checked="isSelected(file.path)"
                                    @update:checked="(val) => toggleSelect(file.path, val)" />
                            </td>
                            <td>
                                <div class="cell-title">{{ songOf(file).title }}</div>
                                <div class="cell-sub">{{ songOf(file).artist }}</div>
                            </td>
                            <td>
                                <span class="tag" :class="songOf(file).qualityClass">{{ songOf(file).quality }}</span>
                            </td>
                            <td class="cell-size">{{ formatFileSize(file.size) }}</td>
                            <td>
                                <div class="row-actions">
                                    <button class="link-action" type="button" title="修改歌名"
                                        @click="openRename(file)">改名</button>
                                    <button v-if="native" class="link-action" type="button"
                                        @click="openLocation(file)">打开位置</button>
                                    <button class="btn-del" type="button" @click="deleteOne(file)">删除</button>
                                </div>
                            </td>
                        </tr>
                        <tr v-if="!store.loading && filtered.length === 0">
                            <td colspan="5" class="empty-cell">
                                {{ store.files.length === 0 ? '曲库为空，去搜索或解析歌单下载音乐吧' : '没有匹配的歌曲' }}
                            </td>
                        </tr>
                    </tbody>
                </table>
            </div>
        </div>

        <n-modal v-model:show="showRename" preset="card" title="修改歌曲信息" class="rename-modal" :bordered="false"
            :mask-closable="!renaming" :style="{ width: 'min(460px, 92vw)' }">
            <template v-if="renameTarget">
                <label class="rename-label" for="rename-title-input">歌名</label>
                <input id="rename-title-input" ref="renameTitleInput" v-model="renameTitle" class="input rename-input"
                    type="text" maxlength="200" autocomplete="off" spellcheck="false" placeholder="输入新的歌名"
                    :disabled="renaming" @keydown.enter.prevent="submitRename" />
                <label class="rename-label rename-label-gap" for="rename-artist-input">歌手</label>
                <input id="rename-artist-input" ref="renameArtistInput" v-model="renameArtist" class="input rename-input"
                    type="text" maxlength="200" autocomplete="off" spellcheck="false"
                    :placeholder="renameArtistPlaceholder" :disabled="renaming"
                    @keydown.enter.prevent="submitRename" />
                <p class="rename-preview">
                    新文件名
                    <span class="rename-preview-name">{{ renamePreview }}</span>
                </p>
                <p class="rename-hint">歌名与歌手分开修改，专辑、音质后缀与扩展名保持不变；保存后会同步内嵌标签，并按插件设置触发飞牛曲库扫描。</p>
                <p v-if="renameError" class="rename-error" role="alert">{{ renameError }}</p>
            </template>
            <template #footer>
                <div class="rename-actions">
                    <n-button size="small" :disabled="renaming" @click="closeRename">取消</n-button>
                    <n-button size="small" type="primary" :loading="renaming" :disabled="!renameTitle.trim()"
                        @click="submitRename">保存</n-button>
                </div>
            </template>
        </n-modal>
    </div>
</template>

<script setup lang="ts">
import { computed, nextTick, onActivated, onMounted, ref, watch } from 'vue'
import { NButton, NCheckbox, NModal, useDialog } from 'naive-ui'
import { useLibraryStore } from '../stores/libraryStore'
import { isNativeRuntime } from '../api/runtimeApi'
import { openFileLocation } from '../api/fileApi'
import { formatFileSize } from '../utils/format'
import type { AudioFileEntry } from '../api/libraryApi'

const store = useLibraryStore()
const dialog = useDialog()
const native = isNativeRuntime()
const keyword = ref('')
const selected = ref<string[]>([])
const showRename = ref(false)
const renameTarget = ref<AudioFileEntry | null>(null)
const renameTitle = ref('')
const renameArtist = ref('')
const renameError = ref('')
const renaming = ref(false)
const renameTitleInput = ref<HTMLInputElement | null>(null)
const renameArtistInput = ref<HTMLInputElement | null>(null)

const filtered = computed(() => {
    const query = keyword.value.trim().toLowerCase()
    if (!query) return store.files
    return store.files.filter((file) => file.name.toLowerCase().includes(query))
})

const allSelected = computed(
    () => filtered.value.length > 0 && filtered.value.every((file) => selected.value.includes(file.path))
)

const someSelected = computed(
    () => selected.value.length > 0 && !allSelected.value
)

/** 把文件名主干按 ` - ` 拆成歌名 / 歌手 / 其余后缀（专辑、音质等）与扩展名。 */
function splitFileParts(file: AudioFileEntry) {
    const base = file.name.replace(/\.[^.]+$/, '')
    const parts = base.split(' - ')
    const extension = file.name.slice(base.length)
    return {
        title: parts[0] || base,
        artist: parts[1] ?? '',
        rest: parts.slice(2),
        extension,
    }
}

function cleanNamePart(raw: string): string {
    return raw.trim()
        .replace(/[\\/:*?"<>|]/g, '_')
        .replace(/[\u0000-\u001f\u007f]/g, '_')
}

const renameArtistPlaceholder = computed(() => {
    const target = renameTarget.value
    if (!target) return '输入歌手'
    return splitFileParts(target).rest.length > 0 ? '输入歌手（必填）' : '输入歌手（可留空）'
})

/** 新文件名预览：与后端一致，分别替换歌名、歌手片段并清洗非法字符。 */
const renamePreview = computed(() => {
    const target = renameTarget.value
    if (!target) return ''
    const { rest, extension } = splitFileParts(target)
    const title = cleanNamePart(renameTitle.value)
    const artist = cleanNamePart(renameArtist.value)
    if (!artist && rest.length > 0) return '（请填写歌手）'
    const segments = [title || '…']
    if (artist) segments.push(artist)
    segments.push(...rest)
    return `${segments.join(' - ')}${extension}`
})

/** 音质标签由扩展名推导；母带等高音质沿用金色标签。 */
const GOLD_QUALITIES = new Set(['flac', 'ape', 'wav'])

function songOf(file: AudioFileEntry) {
    const { title, artist, rest } = splitFileParts(file)
    const quality = (rest.length > 1 ? rest[1] : file.extension).toUpperCase()
    return {
        title,
        artist: artist || '未知歌手',
        quality,
        qualityClass: GOLD_QUALITIES.has(file.extension) ? 'gold' : 'gray',
    }
}

function isSelected(path: string): boolean {
    return selected.value.includes(path)
}

function toggleSelect(path: string, checked: boolean) {
    if (checked) {
        if (!selected.value.includes(path)) selected.value = [...selected.value, path]
    } else {
        selected.value = selected.value.filter((item) => item !== path)
    }
}

function toggleAll(checked: boolean) {
    if (checked) {
        const visible = filtered.value.map((file) => file.path)
        selected.value = Array.from(new Set([...selected.value, ...visible]))
    } else {
        const visible = new Set(filtered.value.map((file) => file.path))
        selected.value = selected.value.filter((path) => !visible.has(path))
    }
}

// 列表刷新后清理已不存在的选中项。
watch(() => store.files, (files) => {
    const existing = new Set(files.map((file) => file.path))
    selected.value = selected.value.filter((path) => existing.has(path))
})

async function reload() {
    await store.load(true)
}

async function openLocation(file: AudioFileEntry) {
    try {
        await openFileLocation(file.path)
    } catch (e) {
        console.error('打开文件位置失败:', e)
    }
}

function notify(type: 'success' | 'error', title: string, description: string) {
    window.$notify?.[type]({ title, description, duration: 3000 })
}

async function deleteOne(file: AudioFileEntry) {
    try {
        const result = await store.remove([file.path])
        if (result.deleted > 0) {
            notify('success', '已删除', `已删除「${songOf(file).title}」`)
        } else {
            notify('error', '删除失败', result.failed[0]?.error || '未知原因')
        }
    } catch (e) {
        notify('error', '删除失败', e instanceof Error ? e.message : String(e))
    }
}

function openRename(file: AudioFileEntry) {
    const { title, artist } = splitFileParts(file)
    renameTarget.value = file
    renameTitle.value = title
    renameArtist.value = artist
    renameError.value = ''
    showRename.value = true
}

function closeRename() {
    if (renaming.value) return
    showRename.value = false
}

watch(showRename, async (visible) => {
    if (visible) {
        await nextTick()
        renameTitleInput.value?.focus()
        renameTitleInput.value?.select()
    } else {
        renameTarget.value = null
        renameError.value = ''
    }
})

async function submitRename() {
    const target = renameTarget.value
    if (!target || renaming.value) return
    const title = renameTitle.value.trim()
    const artist = renameArtist.value.trim()
    const previousParts = splitFileParts(target)
    if (!title) {
        renameError.value = '歌名不能为空'
        renameTitleInput.value?.focus()
        return
    }
    if (title.includes(' - ')) {
        renameError.value = '歌名不能包含 “ - ”：它是文件名中分隔歌名与歌手的分隔符'
        renameTitleInput.value?.focus()
        return
    }
    if (artist.includes(' - ')) {
        renameError.value = '歌手不能包含 “ - ”：它是文件名中分隔歌名与歌手的分隔符'
        renameArtistInput.value?.focus()
        return
    }
    if (!artist && previousParts.rest.length > 0) {
        renameError.value = '歌手不能为空：文件名中还包含专辑或音质等后缀，清空歌手会让后缀错位'
        renameArtistInput.value?.focus()
        return
    }
    const previousLabel = previousParts.artist
        ? `${previousParts.title} - ${previousParts.artist}`
        : previousParts.title
    renaming.value = true
    renameError.value = ''
    try {
        const result = await store.rename(target.path, title, artist)
        showRename.value = false
        if (!result.changed) {
            notify('success', '未改动', '歌名、歌手与原文件名一致')
            return
        }
        if (result.warning) {
            window.$notify?.warning({
                title: '已改名，但标签未同步',
                description: `${result.warning}；飞牛曲库中可能仍显示旧信息`,
                duration: 6000,
            })
        } else {
            const nextParts = splitFileParts(result)
            const nextLabel = nextParts.artist
                ? `${nextParts.title} - ${nextParts.artist}`
                : nextParts.title
            notify('success', '已改名', `「${previousLabel}」→「${nextLabel}」`)
        }
    } catch (e) {
        renameError.value = e instanceof Error ? e.message : String(e)
        if (renameError.value.includes('歌手')) {
            renameArtistInput.value?.focus()
        } else {
            renameTitleInput.value?.focus()
        }
    } finally {
        renaming.value = false
    }
}

function batchDelete() {
    const paths = [...selected.value]
    if (paths.length === 0) return
    dialog.warning({
        title: '批量删除',
        content: `确定删除已勾选的 ${paths.length} 个文件吗？此操作不可恢复。`,
        positiveText: '删除',
        negativeText: '取消',
        onPositiveClick: async () => {
            try {
                const result = await store.remove(paths)
                selected.value = []
                if (result.failed.length > 0) {
                    notify('error', '部分删除失败', `${result.deleted} 个成功，${result.failed.length} 个失败`)
                } else {
                    notify('success', '已删除', `已删除 ${result.deleted} 个文件`)
                }
            } catch (e) {
                notify('error', '删除失败', e instanceof Error ? e.message : String(e))
            }
        },
    })
}

onMounted(() => { void store.load() })
onActivated(() => { void store.load(true) })
</script>

<style scoped>
.library-view {
    display: flex;
    flex-direction: column;
    min-height: 100%;
    min-width: 0;
}

.btn-line.danger {
    color: var(--danger);
    border-color: #e8d2cd;
}

.btn-line.danger:disabled {
    opacity: 0.4;
}

.dir-bar {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 10px 16px;
    background: var(--surface-sunken);
    border: 1px solid var(--border-light);
    border-radius: var(--radius-md);
    min-width: 0;
}

.dir-label {
    flex: none;
    font-family: var(--mono);
    font-size: 9.5px;
    letter-spacing: 0.14em;
    color: var(--text-tertiary);
}

.dir-path {
    flex: 1;
    min-width: 0;
    font-family: var(--mono);
    font-size: 11.5px;
    color: var(--text-secondary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.state-error {
    margin-top: 16px;
    padding: 12px 16px;
    border-radius: var(--radius-md);
    background: var(--danger-weak);
    color: var(--danger);
    font-size: 13px;
}

.card {
    margin-top: 14px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-sm);
    overflow: hidden;
}

.toolbar {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 13px 18px;
    border-bottom: 1px solid var(--border);
}

.input {
    flex: 1;
    min-width: 0;
    height: 36px;
    padding: 0 13px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    font-size: 13px;
    font-family: inherit;
    background: var(--surface-sunken);
    color: var(--text-primary);
    transition: border-color var(--transition), box-shadow var(--transition), background var(--transition);
}

.input:focus {
    outline: none;
    border-color: var(--border-2);
    background: var(--surface);
    box-shadow: 0 0 0 4px rgba(28, 28, 22, 0.05);
}

.input::placeholder {
    color: var(--text-tertiary);
}

.count-text {
    flex: none;
    font-family: var(--mono);
    font-size: 10.5px;
    color: var(--text-tertiary);
    font-variant-numeric: tabular-nums;
}

.table-wrap {
    overflow-x: auto;
}

table {
    width: 100%;
    border-collapse: collapse;
    table-layout: fixed;
}

th {
    font-family: var(--mono);
    font-size: 10.5px;
    font-weight: 500;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-tertiary);
    text-align: left;
    padding: 12px 18px;
    border-bottom: 1px solid var(--border);
    background: transparent;
}

td {
    padding: 13px 18px;
    border-bottom: 1px solid var(--border-light);
    font-size: 13.5px;
    vertical-align: middle;
}

th:last-child {
    text-align: right;
}

tbody tr:last-child td {
    border-bottom: none;
}

tbody tr:hover {
    background: var(--surface-hover);
}

.cell-title {
    font-weight: 500;
    color: var(--text-primary);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.cell-sub {
    font-size: 11.5px;
    color: var(--text-tertiary);
    margin-top: 3px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
}

.cell-size {
    font-family: var(--mono);
    font-size: 11.5px;
    color: var(--text-secondary);
    font-variant-numeric: tabular-nums;
}

.tag {
    display: inline-block;
    font-family: var(--mono);
    font-size: 10px;
    letter-spacing: 0.04em;
    padding: 3px 8px;
    border-radius: 5px;
    white-space: nowrap;
    line-height: 1.55;
    border: 1px solid var(--border-light);
    color: var(--text-secondary);
    background: var(--surface-sunken);
    text-transform: uppercase;
}

.tag.gold {
    color: #86601e;
    border-color: #e6d8b4;
    background: #fbf5e4;
}

.tag.gray {
    color: var(--text-tertiary);
    background: var(--surface-sunken);
    border-color: transparent;
}

.row-actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    justify-content: flex-end;
}

.link-action {
    border: none;
    background: none;
    padding: 4px 9px;
    border-radius: var(--radius-pill);
    color: var(--text-secondary);
    font-size: 12px;
    font-weight: 500;
    font-family: inherit;
    cursor: pointer;
    transition: color var(--transition), background var(--transition);
}

.link-action:hover {
    background: var(--surface-sunken);
    color: var(--text-primary);
}

.btn-del {
    border: 1px solid transparent;
    background: none;
    color: var(--text-tertiary);
    border-radius: var(--radius-pill);
    padding: 4px 9px;
    font-size: 12px;
    font-weight: 500;
    font-family: inherit;
    cursor: pointer;
    transition: color var(--transition), background var(--transition);
}

.btn-del:hover {
    color: var(--danger);
    background: var(--danger-weak);
}

.empty-cell {
    text-align: center;
    color: var(--text-tertiary);
    padding: 44px 18px;
    font-size: 13px;
}

.rename-label {
    display: block;
    margin-bottom: 6px;
    font-size: 12px;
    color: var(--text-secondary);
}

.rename-input {
    width: 100%;
    box-sizing: border-box;
}

.rename-label-gap {
    margin-top: 14px;
}

.rename-preview {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-top: 12px;
    font-size: 12px;
    color: var(--text-tertiary);
}

.rename-preview-name {
    min-width: 0;
    font-family: var(--mono);
    font-size: 11.5px;
    color: var(--text-secondary);
    word-break: break-all;
}

.rename-hint {
    margin-top: 6px;
    font-size: 12px;
    line-height: 1.6;
    color: var(--text-tertiary);
}

.rename-error {
    margin-top: 10px;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--danger-weak);
    color: var(--danger);
    font-size: 12px;
    line-height: 1.5;
}

.rename-actions {
    display: flex;
    justify-content: flex-end;
    gap: 10px;
}

@media (max-width: 767px) {
    table {
        table-layout: auto;
    }

    th,
    td {
        padding: 12px;
    }

    .page-head-actions {
        width: 100%;
    }
}
</style>
