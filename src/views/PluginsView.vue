<template>
    <div class="plugins-view">
        <header class="page-head rise" style="--i: 0">
            <div class="page-head-main">
                <div class="eyebrow">Plugins · 插件</div>
                <div class="page-title">插件中心</div>
                <div class="page-sub">
                    把下载、解析、上传和删除动作接到外部服务上。点击卡片配置，右侧可手动触发扫描。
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
                    <span v-else class="last-result is-muted">尚未触发过扫描</span>

                    <div class="card-actions">
                        <button class="icon-button" type="button" title="立即扫描"
                            :disabled="scanningId === item.id" @click.stop="scanFromCard(item)">
                            <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9"
                                stroke-linecap="round" stroke-linejoin="round"
                                :class="{ spinning: scanningId === item.id }" aria-hidden="true">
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
                <p class="form-hint">下载、上传或删除音乐后触发飞牛音乐库扫描。</p>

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
                </div>

                <div class="form-section">
                    <n-form-item label="触发方式">
                        <n-radio-group v-model:value="form.scanMode" class="mode-group">
                            <n-radio value="immediate">任务完成后立即扫描</n-radio>
                            <n-radio value="delay">完成后延迟扫描</n-radio>
                            <n-radio value="schedule">只按固定间隔扫描</n-radio>
                        </n-radio-group>
                    </n-form-item>

                    <div v-if="form.scanMode === 'delay'" class="form-inline">
                        <span class="form-label">延迟秒数</span>
                        <n-input-number v-model:value="form.delaySeconds" :min="1" :max="3600" size="small"
                            style="width: 130px" />
                    </div>
                    <div v-else-if="form.scanMode === 'schedule'" class="form-inline">
                        <span class="form-label">扫描间隔（分钟）</span>
                        <n-input-number v-model:value="form.intervalMinutes" :min="1" :max="1440" size="small"
                            style="width: 130px" />
                    </div>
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
    </div>
</template>

<script setup lang="ts">
import { computed, onMounted, reactive, ref } from 'vue'
import {
    NButton,
    NForm,
    NFormItem,
    NInput,
    NInputNumber,
    NModal,
    NRadio,
    NRadioGroup,
    NSpin,
    NSwitch,
    useMessage,
} from 'naive-ui'
import {
    fetchPlugins,
    saveFnMusic,
    scanFnMusic,
    testFnMusic,
    type PluginInfo,
    type ScanMode,
} from '../api/plugins'

const message = useMessage()
const loading = ref(true)
const plugins = ref<PluginInfo[]>([])
const active = ref<PluginInfo | null>(null)
const showSettings = ref(false)
const saving = ref(false)
const testing = ref(false)
const scanningId = ref<string | null>(null)

const form = reactive({
    enabled: false,
    baseUrl: '',
    username: '',
    password: '',
    hasPassword: false,
    scanMode: 'delay' as ScanMode,
    delaySeconds: 30,
    intervalMinutes: 30,
    scanAll: false,
    scanOnDelete: true,
})

const pluginLast = computed(() => active.value?.last ?? null)

/** 每个插件使用自己的图标；未提供时回退到站点图标。 */
function pluginIcon(id: string): string {
    return id === 'fnmusic' ? '/plugins/fnmusic.png' : '/favicon.svg'
}

function openSettings(item: PluginInfo) {
    active.value = item
    const config = item.config
    form.enabled = config.enabled
    form.baseUrl = config.baseUrl
    form.username = config.username
    form.password = ''
    form.hasPassword = config.hasPassword
    form.scanMode = config.scanMode
    form.delaySeconds = config.delaySeconds
    form.intervalMinutes = config.intervalMinutes
    form.scanAll = config.scanAll
    form.scanOnDelete = config.scanOnDelete
    showSettings.value = true
}

function payload() {
    return {
        enabled: form.enabled,
        baseUrl: form.baseUrl.trim(),
        username: form.username.trim(),
        password: form.password,
        scanMode: form.scanMode,
        delaySeconds: form.delaySeconds,
        intervalMinutes: form.intervalMinutes,
        scanAll: form.scanAll,
        scanOnDelete: form.scanOnDelete,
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

/** 卡片上的手动扫描：不打开设置弹窗，直接把结果写回卡片。 */
async function scanFromCard(item: PluginInfo) {
    if (scanningId.value) return
    scanningId.value = item.id
    try {
        const report = await scanFnMusic()
        const current = plugins.value.find((value) => value.id === item.id)
        if (current) current.last = report
        if (active.value?.id === item.id) active.value.last = report
        if (report.success) message.success(report.message)
        else message.error(report.message)
    } catch (error) {
        message.error(errorText(error))
    } finally {
        scanningId.value = null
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
    padding-top: 14px;
    margin-top: 4px;
    border-top: 1px solid var(--border);
}

.form-row {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    padding: 2px 0 8px;
}

.form-inline {
    display: flex;
    gap: 12px;
    align-items: center;
    margin: -4px 0 12px;
}

.form-label {
    font-size: 13px;
    color: var(--text);
}

.form-hint {
    margin: 0 0 12px;
    font-size: 12px;
    line-height: 1.6;
    color: var(--text-tertiary, var(--text-secondary));
}

.mode-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
}

.last-scan {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 10px;
    align-items: baseline;
    padding: 10px 12px;
    margin-top: 4px;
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
