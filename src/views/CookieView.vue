<template>
    <div class="cookie-view" :class="{ 'is-narrow': isNarrow }">
        <header class="page-head rise" style="--i: 0">
            <div class="page-head-main">
                <div class="eyebrow">Cookie · 请求头</div>
                <div class="page-title">Cookie 设置</div>
                <div class="page-sub">按视频平台单独保存 Cookie 与自定义请求头；默认预置常用移动端请求头，仅作用于抖音、快手、小红书、微博、西瓜等视频链接</div>
            </div>
        </header>

        <section class="set-card cookie-section rise" style="--i: 1">
            <div class="set-card-title">解析凭据</div>
            <div class="set-card-sub">
                部分视频分享页或音频流需要登录 Cookie / 特定 User-Agent 才能返回完整内容。各平台单独保存、互不影响，保存后立即生效，无需重启。
            </div>

            <div class="platform-tabs" role="tablist" aria-label="视频平台">
                <button v-for="item in status.platforms" :key="item.platform" type="button" role="tab"
                    class="platform-tab" :class="{ active: item.platform === activePlatform }"
                    :aria-selected="item.platform === activePlatform" :disabled="busy"
                    @click="selectPlatform(item.platform)">
                    <span class="platform-dot" :class="{ on: item.configured }" aria-hidden="true"></span>
                    {{ item.name }}
                </button>
            </div>

            <n-form v-if="activeStatus" :label-placement="isNarrow ? 'top' : 'left'"
                :label-width="isNarrow ? undefined : 110">
                <n-form-item label="Cookie">
                    <div class="cookie-field">
                        <n-input v-model:value="cookieDraft" type="textarea" :rows="3" :disabled="busy"
                            :placeholder="cookiePlaceholder" />
                    </div>
                </n-form-item>

                <n-form-item label="请求头">
                    <div class="header-field">
                        <n-input v-model:value="headersDraft" type="textarea" :rows="4" :disabled="busy"
                            :placeholder="headersPlaceholder" />
                        <div class="preset-line">
                            <span class="preset-label">{{ activeStatus.name }} · 默认请求头预设</span>
                            <button class="preset-fill" type="button" :disabled="busy" @click="fillDefaultHeaders">
                                填入默认请求头
                            </button>
                        </div>
                        <pre class="preset-text">{{ activeStatus.defaultHeaders }}</pre>
                        <div v-if="activeStatus.headerNames.length > 0" class="saved-headers">
                            已保存自定义请求头：{{ activeStatus.headerNames.join('、') }}（值不回显；留空保存则保持原值，填写后整体覆盖）
                        </div>
                    </div>
                </n-form-item>

                <n-form-item label="当前状态">
                    <div class="status-line">
                        <n-tag :type="activeStatus.configured ? 'success' : 'default'" size="small" round>
                            {{ activeStatus.configured ? '已配置' : '使用默认预设' }}
                        </n-tag>
                        <n-text depth="3" class="status-detail">{{ statusText }}</n-text>
                    </div>
                </n-form-item>

                <n-form-item label=" ">
                    <n-space>
                        <n-button type="primary" :loading="busy" :disabled="!hasInput" @click="handleSave">
                            保存{{ activeStatus.name }}设置
                        </n-button>
                        <n-button :disabled="busy || !activeStatus.configured" @click="handleClear">
                            清除{{ activeStatus.name }}配置
                        </n-button>
                    </n-space>
                </n-form-item>
            </n-form>

            <n-alert v-if="error" type="error" :show-icon="false" class="feedback">{{ error }}</n-alert>
            <n-alert v-else-if="notice" type="success" :show-icon="false" class="feedback">{{ notice }}</n-alert>

            <div class="tip">
                说明：每个平台的 Cookie 与请求头分别保存在本机同一份独立凭据文件中，互不影响，不会出现在设置快照、任务记录或后端日志里，
                界面仅显示 Cookie 键名与请求头名称摘要。未填写时沿用默认请求头预设（常用移动端 UA + 对应站点 Referer）；
                解析、下载链接刷新和音频文件下载只应用对应平台的配置。Cookie 过期后重新粘贴保存即可。
            </div>
        </section>
    </div>
</template>

<script setup lang="ts">
import { computed, onActivated, onMounted, ref } from 'vue'
import { NAlert, NButton, NForm, NFormItem, NInput, NSpace, NTag, NText } from 'naive-ui'
import { useNarrowLayout } from '../composables/useNarrowLayout'
import {
    clearVideoAuth,
    getVideoAuthStatus,
    saveVideoAuth,
    type VideoAuthStatus,
} from '../api/videoAuthApi'

const isNarrow = useNarrowLayout()
const cookieDraft = ref('')
const headersDraft = ref('')
const busy = ref(false)
const error = ref('')
const notice = ref('')
const activePlatform = ref('douyin')
const status = ref<VideoAuthStatus>({ configured: false, platforms: [] })

const activeStatus = computed(
    () => status.value.platforms.find((item) => item.platform === activePlatform.value) ?? null,
)

const hasInput = computed(() => Boolean(cookieDraft.value.trim() || headersDraft.value.trim()))

const cookiePlaceholder = computed(() => {
    const current = activeStatus.value
    if (!current) return '可整行粘贴，例如 sessionid=...; uid_tt=...'
    if (current.cookieLength > 0) {
        return `已保存 Cookie（${current.cookieLength} 字符${current.cookieKeys ? ` · ${current.cookieKeys}` : ''}）；出于安全不回显，留空保存保持原值，重新粘贴则覆盖`
    }
    return '可整行粘贴，例如 sessionid=...; uid_tt=...（留空表示不设置）'
})

const headersPlaceholder = computed(() => {
    const current = activeStatus.value
    if (!current) return '每行一条 Name: Value'
    if (current.headerNames.length > 0) {
        return '已保存自定义请求头，值不回显；留空保存保持原值，填写后整体覆盖（每行一条 Name: Value）'
    }
    return '留空使用下方默认请求头预设；也可点击「填入默认请求头」后修改，每行一条 Name: Value'
})

const statusText = computed(() => {
    const current = activeStatus.value
    if (!current) return ''
    if (!current.configured) {
        return '未保存自定义凭据，按默认请求头预设匿名解析'
    }
    const parts: string[] = []
    if (current.cookieLength > 0) {
        parts.push(`Cookie ${current.cookieLength} 字符${current.cookieKeys ? ` · ${current.cookieKeys}` : ''}`)
    }
    if (current.headerNames.length > 0) {
        parts.push(`请求头：${current.headerNames.join('、')}`)
    }
    return parts.join(' / ')
})

function selectPlatform(platform: string) {
    if (busy.value || platform === activePlatform.value) return
    activePlatform.value = platform
    cookieDraft.value = ''
    headersDraft.value = ''
    error.value = ''
    notice.value = ''
}

function fillDefaultHeaders() {
    const current = activeStatus.value
    if (!current || busy.value) return
    headersDraft.value = current.defaultHeaders
    error.value = ''
    notice.value = ''
}

async function load() {
    try {
        status.value = await getVideoAuthStatus()
        if (!status.value.platforms.some((item) => item.platform === activePlatform.value)) {
            activePlatform.value = status.value.platforms[0]?.platform ?? 'douyin'
        }
    } catch (e) {
        error.value = e instanceof Error ? e.message : String(e)
    }
}

async function handleSave() {
    const target = activeStatus.value
    if (!target) return
    const cookie = cookieDraft.value.trim() ? cookieDraft.value : undefined
    const headers = headersDraft.value.trim() ? headersDraft.value : undefined
    if (cookie === undefined && headers === undefined) return
    error.value = ''
    notice.value = ''
    busy.value = true
    try {
        status.value = await saveVideoAuth(target.platform, cookie, headers)
        cookieDraft.value = ''
        headersDraft.value = ''
        notice.value = `已保存「${target.name}」设置，解析与下载立即生效`
    } catch (e) {
        error.value = e instanceof Error ? e.message : String(e)
    } finally {
        busy.value = false
    }
}

async function handleClear() {
    const target = activeStatus.value
    if (!target) return
    error.value = ''
    notice.value = ''
    busy.value = true
    try {
        await clearVideoAuth(target.platform)
        cookieDraft.value = ''
        headersDraft.value = ''
        status.value = await getVideoAuthStatus()
        notice.value = `已清除「${target.name}」配置，恢复默认请求头预设`
    } catch (e) {
        error.value = e instanceof Error ? e.message : String(e)
    } finally {
        busy.value = false
    }
}

onMounted(load)
onActivated(load)
</script>

<style scoped>
.cookie-view {
    width: 100%;
    max-width: 980px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    min-height: 100%;
}

.cookie-view.is-narrow {
    max-width: none;
}

.platform-tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    padding: 4px;
    margin: 4px 0 18px;
    width: fit-content;
    max-width: 100%;
    background: var(--surface-sunken);
    border: 1px solid var(--border-light);
    border-radius: 999px;
}

.platform-tab {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0 14px;
    border: 1px solid transparent;
    border-radius: 999px;
    background: transparent;
    color: var(--text-secondary);
    font-family: inherit;
    font-size: 12.5px;
    font-weight: 500;
    cursor: pointer;
    transition: color var(--transition), background var(--transition), border-color var(--transition), box-shadow var(--transition);
}

.platform-tab:hover:not(:disabled) {
    color: var(--text-primary);
    background: var(--surface);
}

.platform-tab.active {
    color: var(--text-primary);
    background: var(--surface);
    border-color: var(--border);
    box-shadow: var(--shadow-sm);
}

.platform-tab:disabled {
    cursor: default;
    opacity: 0.65;
}

.platform-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--text-tertiary);
    opacity: 0.4;
}

.platform-dot.on {
    background: var(--accent);
    opacity: 1;
}

.cookie-section :deep(.n-form-item) {
    padding: 14px 0;
    margin-bottom: 0;
    border-bottom: 1px solid var(--border-light);
}

.cookie-section :deep(.n-form-item:last-child) {
    border-bottom: none;
}

.cookie-section :deep(.n-form-item-label) {
    font-weight: 500;
    color: var(--text-primary);
    text-align: left;
    justify-content: flex-start;
}

.cookie-section :deep(.n-form-item-blank) {
    flex: 1 1 auto;
    min-width: 0;
}

.cookie-section :deep(.n-form .n-button.n-button--primary-type) {
    border-radius: 999px;
    height: 36px;
    font-size: 13px;
}

.cookie-field,
.header-field {
    width: 100%;
    min-width: 0;
    display: flex;
    flex-direction: column;
}

.preset-line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    width: 100%;
    margin-top: 8px;
}

.preset-label {
    font-size: 11.5px;
    color: var(--text-tertiary);
}

.preset-fill {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    font-size: 12px;
    font-family: inherit;
    cursor: pointer;
    transition: opacity var(--transition);
}

.preset-fill:hover:not(:disabled) {
    text-decoration: underline;
}

.preset-fill:disabled {
    opacity: 0.4;
    cursor: default;
}

.preset-text {
    width: 100%;
    margin: 6px 0 0;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--surface-sunken);
    border: 1px solid var(--border-light);
    color: var(--text-secondary);
    font-family: var(--mono);
    font-size: 11px;
    line-height: 1.6;
    white-space: pre-wrap;
    word-break: break-all;
    box-sizing: border-box;
}

.saved-headers {
    width: 100%;
    margin-top: 6px;
    font-size: 11.5px;
    line-height: 1.6;
    color: var(--text-tertiary);
}

.status-line {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
}

.status-detail {
    font-size: 12.5px;
}

.feedback {
    margin: 12px 0;
}

.tip {
    margin-top: 12px;
    font-size: 12px;
    line-height: 1.7;
    color: var(--text-secondary);
}

@media (min-width: 768px) {
    .cookie-section :deep(.n-form-item) {
        display: flex;
        align-items: flex-start;
        gap: 20px;
    }

    .cookie-section :deep(.n-form-item-label) {
        padding-top: 8px;
        padding-bottom: 0;
    }
}

@media (max-width: 767px) {
    .set-card {
        padding: 16px 14px;
    }

    .platform-tabs {
        width: 100%;
        border-radius: 16px;
    }

    .platform-tab {
        flex: 1 1 auto;
        justify-content: center;
    }
}
</style>
