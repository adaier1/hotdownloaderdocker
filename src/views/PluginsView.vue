<template>
    <div class="plugins-view">
        <header class="page-head rise" style="--i: 0">
            <div class="page-head-main">
                <div class="eyebrow">Plugins · 插件</div>
                <div class="page-title">插件中心</div>
                <div class="page-sub">
                    把下载、解析、上传和删除动作接到外部服务上。点击卡片配置，卡片右下角可直接触发该插件的主动作。
                </div>
            </div>
        </header>

        <div v-if="loading" class="state-wrapper">
            <n-spin size="medium" />
        </div>

        <section v-else class="plugin-grid">
            <div v-for="item in plugins" :key="item.id" class="plugin-card rise" style="--i: 1" role="button"
                tabindex="0" @click="openSettings(item)" @keydown.enter.prevent="openSettings(item)"
                @keydown.space.prevent="openSettings(item)">
                <div class="card-top">
                    <div class="plugin-icon">
                        <img :src="pluginIcon(item.id)" alt="" />
                    </div>
                    <div class="plugin-meta">
                        <div class="plugin-name">{{ item.name }}</div>
                        <div class="plugin-desc">{{ item.description }}</div>
                    </div>
                    <span class="plugin-tag" :class="item.config.enabled ? 'is-on' : 'is-off'">
                        {{ item.config.enabled ? '已启用' : '未启用' }}
                    </span>
                </div>

                <div class="card-foot">
                    <span v-if="item.last" class="last-result" :class="{ 'is-error': !item.last.success }">
                        {{ formatTime(item.last.at) }} · {{ item.last.trigger }} ·
                        {{ item.last.success ? '成功' : '失败' }}
                    </span>
                    <span v-else class="last-result is-muted">{{ emptyHint(item) }}</span>

                    <div class="card-actions">
                        <button class="icon-button" type="button" :title="actionTitle(item)"
                            :disabled="busyId === item.id" @click.stop="runCardAction(item)">
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"
                                stroke-linecap="round" stroke-linejoin="round"
                                :class="{ spinning: busyId === item.id }" aria-hidden="true">
                                <path d="M20.5 12a8.5 8.5 0 1 1-2.5-6" />
                                <path d="M20.5 3.5V9H15" />
                            </svg>
                        </button>
                        <button class="icon-button" type="button" title="插件设置" @click.stop="openSettings(item)">
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"
                                stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
                                <circle cx="12" cy="12" r="3" />
                                <path
                                    d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1 0 2.83 2 2 0 0 1-2.83 0l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-2 2 2 2 0 0 1-2-2v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83 0 2 2 0 0 1 0-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1-2-2 2 2 0 0 1 2-2h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 0-2.83 2 2 0 0 1 2.83 0l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 2-2 2 2 0 0 1 2 2v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 0 2 2 0 0 1 0 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 2 2 2 2 0 0 1-2 2h-.09a1.65 1.65 0 0 0-1.51 1z" />
                            </svg>
                        </button>
                    </div>
                </div>
            </div>
        </section>

        <n-modal v-model:show="showSettings" preset="card" title="飞牛音乐库" class="plugin-modal" :bordered="false"
            style="max-width: 560px">
            <template #header-extra>
                <span class="modal-sub">fnOS · trim.music</span>
            </template>

            <n-form label-placement="top" :show-feedback="false">
                <div class="form-row">
                    <span class="form-label">启用插件</span>
                    <n-switch v-model:value="form.enabled" />
                </div>
                <p class="form-hint">下载、上传、删除或修改歌名后触发飞牛音乐库扫描。</p>

                <n-form-item label="NAS 地址">
                    <n-input v-model:value="form.baseUrl" placeholder="http://192.168.1.10:5666" clearable />
                </n-form-item>
                <p class="form-hint">填域名或 IP:端口即可，会自动补全 /music/api/v1。</p>

                <div class="form-grid">
                    <n-form-item label="账号">
                        <n-input v-model:value="form.username" placeholder="飞牛音乐账号" clearable />
                    </n-form-item>
                    <n-form-item label="密码">
                        <n-input v-model:value="form.password" type="password" show-password-on="click"
                            :placeholder="form.hasPassword ? '已保存，留空不修改' : '飞牛音乐密码'" clearable />
                    </n-form-item>
                </div>

                <div class="form-section">
                    <n-form-item label="扫描范围">
                        <n-radio-group v-model:value="form.scanAll">
                            <n-radio :value="false">增量扫描</n-radio>
                            <n-radio :value="true">全量扫描</n-radio>
                        </n-radio-group>
                    </n-form-item>
                    <div class="form-inline library-row">
                        <span class="form-label">扫描音乐库</span>
                        <n-select v-model:value="form.libraryGuid" :options="libraryOptions"
                            :loading="librariesLoading" placeholder="全部音乐库"
                            style="flex: 1; min-width: 0" />
                        <n-button quaternary size="small" :loading="librariesLoading"
                            :disabled="!form.baseUrl.trim() || !form.username.trim()"
                            @click="loadLibraries(true)">刷新</n-button>
                    </div>
                    <p class="form-hint">
                        {{ librariesError || '默认扫描账号下全部音乐库；也可只选其中一个音乐库。' }}
                    </p>
                </div>

                <div class="form-section">
                    <n-form-item label="触发方式">
                        <n-radio-group v-model:value="form.scanMode" class="mode-group">
                            <n-radio value="immediate">任务完成后立即扫描</n-radio>
                            <n-radio value="delay">完成后延迟扫描</n-radio>
                        </n-radio-group>
                    </n-form-item>

                    <div v-if="form.scanMode === 'delay'" class="form-inline">
                        <span class="form-label">延迟秒数</span>
                        <n-input-number v-model:value="form.delaySeconds" :min="1" :max="3600" size="small"
                            style="width: 130px" />
                    </div>
                </div>

                <div class="form-section">
                    <div class="form-row">
                        <span class="form-label">定时扫描</span>
                        <n-switch v-model:value="form.scheduleEnabled" />
                    </div>
                    <p class="form-hint">独立开关：按固定间隔自动扫描，不影响上面的任务触发扫描。</p>

                    <template v-if="form.scheduleEnabled">
                        <div class="form-inline">
                            <span class="form-label">扫描间隔（分钟）</span>
                            <n-input-number v-model:value="form.intervalMinutes" :min="1" :max="1440"
                                size="small" style="width: 130px" />
                        </div>
                        <div class="form-inline library-row">
                            <span class="form-label">定时扫描音乐库</span>
                            <n-select v-model:value="form.scheduleLibraryGuids" multiple filterable clearable
                                :options="scheduleLibraryOptions" :loading="librariesLoading"
                                :render-label="renderScheduleLibraryLabel" :show-checkmark="false"
                                :max-tag-count="3" placeholder="不选则扫描全部音乐库"
                                style="flex: 1; min-width: 0" />
                            <n-button quaternary size="small" :loading="librariesLoading"
                                :disabled="!form.baseUrl.trim() || !form.username.trim()"
                                @click="loadLibraries(true)">刷新</n-button>
                        </div>
                        <p class="form-hint">
                            {{ librariesError || '可多选，已选音乐库选项前会显示 ✓；不选则扫描全部音乐库。' }}
                        </p>
                    </template>
                </div>

                <div class="form-section">
                    <div class="form-row">
                        <span class="form-label">删除音乐时也触发扫描</span>
                        <n-switch v-model:value="form.scanOnDelete" />
                    </div>
                    <p class="form-hint">删除只影响触发，扫描范围仍由上面的选项决定。</p>
                </div>
            </n-form>

            <div v-if="pluginLast" class="last-scan">
                <span class="last-scan-title">最近一次</span>
                <span>{{ formatTime(pluginLast.at) }} · {{ pluginLast.trigger }}</span>
                <span class="last-scan-msg" :class="{ 'is-error': !pluginLast.success }">{{ pluginLast.message }}</span>
            </div>

            <template #footer>
                <div class="modal-actions">
                    <n-button quaternary :loading="testing" :disabled="saving" @click="test">测试连接</n-button>
                    <n-button type="primary" :loading="saving" @click="save">保存</n-button>
                </div>
            </template>
        </n-modal>

        <SpeakerCenterPanel v-model:show="showXiaomi" @changed="reload" />
    </div>
</template>

<script setup lang="ts">
import { computed, h, onMounted, reactive, ref } from 'vue'
import {
    NButton,
    NForm,
    NFormItem,
    NInput,
    NInputNumber,
    NModal,
    NRadio,
    NRadioGroup,
    NSelect,
    NSpin,
    NSwitch,
    useMessage,
} from 'naive-ui'
import SpeakerCenterPanel from '../components/plugins/SpeakerCenterPanel.vue'
import {
    fetchFnMusicLibraries,
    fetchPlugins,
    saveFnMusic,
    scanFnMusic,
    testFnMusic,
    type FnMusicConfig,
    type FnMusicLibrary,
    type PluginInfo,
    type ScanMode,
} from '../api/plugins'
import { syncXiaomi } from '../api/xiaomi'

const message = useMessage()
const loading = ref(true)
const plugins = ref<PluginInfo[]>([])
const active = ref<PluginInfo | null>(null)
const showSettings = ref(false)
const showXiaomi = ref(false)
const saving = ref(false)
const testing = ref(false)
const busyId = ref<string | null>(null)
const libraries = ref<FnMusicLibrary[]>([])
const librariesLoading = ref(false)
const librariesError = ref('')

/** 下拉框里代表「全部音乐库」的哨兵值，提交时转回空字符串。 */
const ALL_LIBRARIES = '__all__'

const form = reactive({
    enabled: false,
    baseUrl: '',
    username: '',
    password: '',
    hasPassword: false,
    scanMode: 'delay' as ScanMode,
    delaySeconds: 30,
    scheduleEnabled: false,
    intervalMinutes: 720,
    scheduleLibraryGuids: [] as string[],
    scanAll: false,
    libraryGuid: ALL_LIBRARIES,
    scanOnDelete: true,
})

const pluginLast = computed(() => active.value?.last ?? null)

function libraryLabel(library: FnMusicLibrary): string {
    if (library.name) return library.name
    // 列表未返回名称时只取路径最后一级，避免下拉里出现整段长路径。
    const segment = library.path.replace(/\/+$/, '').split('/').pop()
    return segment || library.guid
}

const libraryOptions = computed(() => {
    const options = [
        { label: '全部音乐库', value: ALL_LIBRARIES },
        ...libraries.value.map((library) => ({
            label: libraryLabel(library),
            value: library.guid,
        })),
    ]
    if (
        form.libraryGuid &&
        form.libraryGuid !== ALL_LIBRARIES &&
        !options.some((option) => option.value === form.libraryGuid)
    ) {
        options.push({ label: '已保存的音乐库（未在当前列表中）', value: form.libraryGuid })
    }
    return options
})

const scheduleLibraryOptions = computed(() => {
    const options = libraries.value.map((library) => ({
        label: libraryLabel(library),
        value: library.guid,
    }))
    for (const guid of form.scheduleLibraryGuids) {
        if (!options.some((option) => option.value === guid)) {
            options.push({ label: '已保存的音乐库（未在当前列表中）', value: guid })
        }
    }
    return options
})

/** 多选下拉自定义选项：已勾选的音乐库在名称前显示 ✓。 */
function renderScheduleLibraryLabel(option: any, selected: boolean) {
    const label = typeof option.label === 'string' ? option.label : String(option.value ?? '')
    return h('span', { style: 'display: inline-flex; align-items: center; gap: 8px;' }, [
        h('span', {
            style: {
                width: '14px',
                display: 'inline-flex',
                justifyContent: 'center',
                fontWeight: '700',
                color: selected ? 'var(--primary-color, #18a058)' : 'transparent',
            },
        }, '✓'),
        h('span', label),
    ])
}

/** 每个插件使用自己的图标；未提供时回退到站点图标。 */
function pluginIcon(id: string): string {
    if (id === 'fnmusic') return '/plugins/fnmusic.png'
    if (id === 'xiaomi') return '/plugins/xiaomi.svg'
    return '/favicon.svg'
}

/** 卡片底部空状态：每个插件的「最近一次」含义不同。 */
function emptyHint(item: PluginInfo): string {
    if (item.id === 'xiaomi') return '还没有关联小米账号'
    return '尚未触发过扫描'
}

function actionTitle(item: PluginInfo): string {
    return item.action === 'sync' ? '重新读音箱列表' : '立即扫描'
}

function openSettings(item: PluginInfo) {
    active.value = item
    // 小米插件有自己的向导面板；其余插件共用飞牛表单。
    if (item.id === 'xiaomi') {
        showXiaomi.value = true
        return
    }
    const config = item.config as FnMusicConfig
    form.enabled = config.enabled
    form.baseUrl = config.baseUrl
    form.username = config.username
    form.password = ''
    form.hasPassword = config.hasPassword
    form.scanMode = config.scanMode
    form.delaySeconds = config.delaySeconds
    form.scheduleEnabled = config.scheduleEnabled
    form.intervalMinutes = config.intervalMinutes
    form.scheduleLibraryGuids = [...config.scheduleLibraryGuids]
    form.scanAll = config.scanAll
    form.libraryGuid = config.libraryGuid || ALL_LIBRARIES
    form.scanOnDelete = config.scanOnDelete
    librariesError.value = ''
    showSettings.value = true
    void loadLibraries(false)
}

function payload() {
    return {
        enabled: form.enabled,
        baseUrl: form.baseUrl.trim(),
        username: form.username.trim(),
        password: form.password,
        scanMode: form.scanMode,
        delaySeconds: form.delaySeconds,
        scheduleEnabled: form.scheduleEnabled,
        intervalMinutes: form.intervalMinutes,
        scheduleLibraryGuids: form.scheduleLibraryGuids,
        scanAll: form.scanAll,
        libraryGuid: form.libraryGuid === ALL_LIBRARIES ? '' : form.libraryGuid,
        scanOnDelete: form.scanOnDelete,
    }
}

/** 拉取飞牛音乐里的音乐库列表；手动点刷新时失败才弹提示。 */
async function loadLibraries(notifyOnError: boolean) {
    if (!form.baseUrl.trim() || !form.username.trim()) {
        libraries.value = []
        librariesError.value = '请先填写 NAS 地址和账号，再刷新音乐库列表。'
        return
    }
    librariesLoading.value = true
    librariesError.value = ''
    try {
        const result = await fetchFnMusicLibraries(payload())
        if (result.ok) {
            libraries.value = result.libraries
            if (result.libraries.length === 0) librariesError.value = '账号下还没有音乐库。'
        } else {
            libraries.value = []
            librariesError.value = result.message || '读取音乐库列表失败'
            if (notifyOnError) message.error(librariesError.value)
        }
    } catch (error) {
        libraries.value = []
        librariesError.value = errorText(error)
        if (notifyOnError) message.error(librariesError.value)
    } finally {
        librariesLoading.value = false
    }
}

function applyList(list: PluginInfo[]) {
    plugins.value = list
    const current = list.find((item) => item.id === active.value?.id)
    if (current) active.value = current
}

async function load() {
    loading.value = true
    try {
        plugins.value = await fetchPlugins()
    } catch (error) {
        message.error(errorText(error))
    } finally {
        loading.value = false
    }
}

/** 子面板里改过状态后重新拉一次列表，不显示整页 loading。 */
async function reload() {
    try {
        plugins.value = await fetchPlugins()
    } catch (error) {
        message.error(errorText(error))
    }
}

async function save() {
    saving.value = true
    try {
        applyList(await saveFnMusic(payload()))
        form.password = ''
        form.hasPassword = true
        message.success('插件设置已保存')
        showSettings.value = false
    } catch (error) {
        message.error(errorText(error))
    } finally {
        saving.value = false
    }
}

async function test() {
    testing.value = true
    try {
        const result = await testFnMusic(payload())
        if (result.ok) message.success(result.message)
        else message.error(result.message)
    } catch (error) {
        message.error(errorText(error))
    } finally {
        testing.value = false
    }
}

/** 卡片上的动作：飞牛立即扫描，小米读音箱。都不打开弹窗。 */
async function runCardAction(item: PluginInfo) {
    if (busyId.value) return
    busyId.value = item.id
    try {
        if (item.action === 'sync') {
            const report = await syncXiaomi()
            await reload()
            if (report.outcome === 'ok') message.success(`读出 ${report.count} 台音箱`)
            else if (report.outcome === 'empty') message.warning('账号下没有小爱音箱')
            else message.error(report.error || '读取音箱失败')
            return
        }
        const report = await scanFnMusic()
        const current = plugins.value.find((value) => value.id === item.id)
        if (current) current.last = report
        if (active.value?.id === item.id) active.value.last = report
        if (report.success) message.success(report.message)
        else message.error(report.message)
    } catch (error) {
        message.error(errorText(error))
    } finally {
        busyId.value = null
    }
}

function formatTime(at: number): string {
    const date = new Date(at)
    const pad = (value: number) => String(value).padStart(2, '0')
    return `${date.getMonth() + 1}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`
}

function errorText(error: unknown): string {
    return error instanceof Error ? error.message : String(error)
}

onMounted(load)
</script>

<style scoped>
.plugins-view {
    display: flex;
    flex-direction: column;
    gap: 18px;
}

.state-wrapper {
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 60px 0;
}

.plugin-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(320px, 1fr));
    gap: 14px;
}

.plugin-card {
    display: flex;
    flex-direction: column;
    gap: 16px;
    padding: 18px;
    font-family: inherit;
    text-align: left;
    cursor: pointer;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 14px;
    box-shadow: var(--shadow-sm);
    transition: border-color var(--transition), box-shadow var(--transition), transform var(--transition);
}

.plugin-card:hover {
    border-color: var(--accent);
    box-shadow: var(--shadow-md);
    transform: translateY(-1px);
}

.plugin-card:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
}

.card-top {
    display: flex;
    gap: 12px;
    align-items: flex-start;
}

.plugin-icon {
    flex-shrink: 0;
    width: 42px;
    height: 42px;
    overflow: hidden;
    border-radius: 11px;
}

.plugin-icon img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
}

.plugin-meta {
    flex: 1;
    min-width: 0;
}

.plugin-name {
    font-size: 15px;
    font-weight: 600;
    color: var(--text);
}

.plugin-desc {
    margin-top: 4px;
    font-size: 12.5px;
    line-height: 1.6;
    color: var(--text-secondary);
}

.plugin-tag {
    flex-shrink: 0;
    padding: 2px 9px;
    font-size: 11.5px;
    border-radius: 999px;
}

.plugin-tag.is-on {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 12%, transparent);
}

.plugin-tag.is-off {
    color: var(--text-secondary);
    background: var(--bg);
}

.card-foot {
    display: flex;
    gap: 10px;
    align-items: center;
    justify-content: space-between;
    padding-top: 12px;
    border-top: 1px solid var(--border);
}

.last-result {
    overflow: hidden;
    font-size: 12px;
    color: var(--text-secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
}

.last-result.is-error {
    color: var(--danger, #d03050);
}

.last-result.is-muted {
    color: var(--text-tertiary, var(--text-secondary));
}

.card-actions {
    display: flex;
    flex-shrink: 0;
    gap: 4px;
}

.icon-button {
    display: flex;
    align-items: center;
    justify-content: center;
    width: 28px;
    height: 28px;
    padding: 0;
    color: var(--text-secondary);
    cursor: pointer;
    background: none;
    border: none;
    border-radius: 8px;
    transition: color var(--transition), background var(--transition);
}

.icon-button:hover:not(:disabled) {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
}

.icon-button:disabled {
    cursor: default;
    opacity: 0.7;
}

.icon-button svg {
    width: 16px;
    height: 16px;
}

.spinning {
    animation: spin 0.9s linear infinite;
}

@keyframes spin {
    to {
        transform: rotate(360deg);
    }
}

.modal-sub {
    font-size: 12px;
    color: var(--text-tertiary, var(--text-secondary));
}

.form-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0 14px;
}

.form-section {
    padding-top: 16px;
    margin-top: 16px;
    border-top: 1px solid var(--border);
}

.form-row {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    padding: 2px 0 10px;
}

.form-inline {
    display: flex;
    gap: 12px;
    align-items: center;
    margin: 8px 0 0;
    padding-left: 22px;
}

.form-label {
    font-size: 14px;
    font-weight: 500;
    color: var(--text);
}

.form-hint {
    margin: 6px 0 16px;
    font-size: 12px;
    line-height: 1.6;
    color: var(--text-tertiary, var(--text-secondary));
}

.mode-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
}

.last-scan {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 10px;
    align-items: baseline;
    padding: 10px 12px;
    margin-top: 0;
    font-size: 12px;
    color: var(--text-secondary);
    background: var(--bg);
    border-radius: 9px;
}

.last-scan-title {
    font-weight: 600;
    color: var(--text);
}

.last-scan-msg.is-error {
    color: var(--danger, #d03050);
}

.modal-actions {
    display: flex;
    gap: 8px;
    justify-content: flex-end;
}

@media (max-width: 640px) {
    .form-grid {
        grid-template-columns: 1fr;
    }
}
</style>
