<template>
    <div class="settings-view" :class="{ 'is-narrow': isNarrow }">
        <header class="page-head rise" style="--i: 0">
            <div class="page-head-main">
                <div class="eyebrow">Settings · 设置</div>
                <div class="page-title">设置</div>
                <div class="page-sub">音质、下载目录、命名规则与通知。改动会立即生效并写入本地配置。</div>
            </div>
        </header>

        <n-alert v-if="settingsStore.saveError" type="error" class="settings-alert">
            设置保存失败：{{ settingsStore.saveError }}
        </n-alert>
        <n-alert v-if="settingsStore.conflictFields.length" type="warning" class="settings-alert">
            以下设置已在其他页面更新，请逐项选择要保留的值：
            <div v-for="field in settingsStore.conflictFields" :key="field" class="conflict-row">
                <span>{{ settingLabel(field) }}</span>
                <n-button size="small" @click="settingsStore.resolveConflict(field, false)">使用最新设置</n-button>
                <n-button size="small" type="primary" @click="settingsStore.resolveConflict(field, true)">保留本页修改</n-button>
            </div>
        </n-alert>
        <!-- 平台账号登录已移至左侧「账号设置」页面统一管理。 -->

        <!-- 安全设置：仅 Web 版支持修改访问密码（桌面端不经过 HTTP 认证） -->
        <div v-if="!native" class="set-card rise" style="--i: 1">
            <div class="set-card-title">安全设置</div>
            <n-form :label-placement="isNarrow ? 'top' : 'left'" :label-width="isNarrow ? undefined : 200">
                <SecuritySetting />
            </n-form>
        </div>

        <!-- MCP 接入：仅 Web 版提供，展示带密钥的接入链接 -->
        <div v-if="!native" class="set-card rise" style="--i: 2">
            <div class="set-card-title">MCP 接入</div>
            <n-form :label-placement="isNarrow ? 'top' : 'left'" :label-width="isNarrow ? undefined : 200">
                <McpSetting />
            </n-form>
        </div>

        <!-- 快捷指令：给 iOS 捷径等脚本直接调用，解析后自动建任务 -->
        <div v-if="!native" class="set-card rise" style="--i: 3">
            <div class="set-card-title">快捷指令</div>
            <n-form :label-placement="isNarrow ? 'top' : 'left'" :label-width="isNarrow ? undefined : 200">
                <ShortcutSetting />
            </n-form>
        </div>

        <!-- 通知设置：飞书机器人推送（仅 Web 版） -->
        <div v-if="!native" class="set-card rise" style="--i: 4">
            <div class="set-card-title">通知设置</div>
            <n-form :label-placement="isNarrow ? 'top' : 'left'" :label-width="isNarrow ? undefined : 200">
                <FeishuNotifySetting />
            </n-form>
        </div>

        <div class="set-card rise" style="--i: 5">
            <div class="set-card-title">基本设置</div>
            <n-form :label-placement="isNarrow ? 'top' : 'left'" :label-width="isNarrow ? undefined : 200">
                <QualitySetting />
                <DowngradeSetting />
                <ClearHistoryButton />
            </n-form>
        </div>

        <div class="set-card rise" style="--i: 6">
            <div class="set-card-title">下载设置</div>
            <n-form :label-placement="isNarrow ? 'top' : 'left'" :label-width="isNarrow ? undefined : 200">
                <DirectorySetting />
                <NamingTemplate />
                <ArtistSeparator />
                <NamingPreview />
                <WriteMetadataSetting />
                <DownloadLrcSetting />
                <ConcurrencySetting />
                <DuplicateStrategySetting />
                <NotifySetting v-if="native" />
                <FfmpegPathSetting />
            </n-form>
        </div>

        <!-- 检查更新组件 -->
        <UpdateChecker v-if="native" />

        <!-- 关于入口（始终位于页面底部） -->
        <div class="about-entry">
            <n-button text @click="goAbout">关于 HotDownloader</n-button>
        </div>
    </div>
</template>

<script setup lang="ts">
import { useNarrowLayout } from '../composables/useNarrowLayout'
import { useRouter } from 'vue-router'
import { NForm, NButton, NAlert } from 'naive-ui'
import QualitySetting from '../components/settings/QualitySetting.vue'
import DowngradeSetting from '../components/settings/DowngradeSetting.vue'
import DirectorySetting from '../components/settings/DirectorySetting.vue'
import NamingTemplate from '../components/settings/NamingTemplate.vue'
import ArtistSeparator from '../components/settings/ArtistSeparator.vue'
import NamingPreview from '../components/settings/NamingPreview.vue'
import ConcurrencySetting from '../components/settings/ConcurrencySetting.vue'
import ClearHistoryButton from '../components/settings/ClearHistoryButton.vue'
import WriteMetadataSetting from '../components/settings/WriteMetadataSetting.vue'
import DownloadLrcSetting from '../components/settings/DownloadLrcSetting.vue'
import SecuritySetting from '../components/settings/SecuritySetting.vue'
import McpSetting from '../components/settings/McpSetting.vue'
import ShortcutSetting from '../components/settings/ShortcutSetting.vue'
import FeishuNotifySetting from '../components/settings/FeishuNotifySetting.vue'
import DuplicateStrategySetting from '../components/settings/DuplicateStrategySetting.vue'
import NotifySetting from '../components/settings/NotifySetting.vue'
import UpdateChecker from '../components/settings/UpdateChecker.vue'
import FfmpegPathSetting from '../components/settings/FfmpegPathSetting.vue'
import { isNativeRuntime } from '../api/runtimeApi'
import { useSettingsStore } from '../stores/settingsStore'
import type { Settings } from '../types'

const router = useRouter()

// 移动端响应式布局状态
const isNarrow = useNarrowLayout()
const native = isNativeRuntime()
const settingsStore = useSettingsStore()

const settingLabels: Partial<Record<keyof Settings, string>> = {
    defaultQuality: '默认音质',
    autoDowngrade: '自动降级',
    qualityDowngradeOrder: '音质降级顺序',
    downloadDir: '下载目录',
    namingTemplate: '文件命名规则',
    maxConcurrent: '并发下载数',
    artistSeparator: '歌手连接符',
    safFolderUri: 'Android 文件夹',
    safFolderName: 'Android 文件夹名称',
    writeMetadata: '写入元数据',
    downloadLrc: '下载歌词',
    downloadLrcFormat: '歌词文件格式',
    downloadLrcTranslation: '歌词文件翻译',
    lyricRomanization: '歌词罗马音',
    duplicateStrategy: '重复文件处理',
    notifyOnComplete: '完成通知',
    ffmpegPath: 'FFmpeg 路径',
}

function settingLabel(field: keyof Settings): string {
    return settingLabels[field] ?? field
}

function goAbout() {
    router.push('/settings/about')
}
</script>

<style scoped>
.settings-view {
    width: 100%;
    max-width: 980px;
    min-width: 0;
    /* 让设置页占满父容器高度，使用 flex 列布局 */
    display: flex;
    flex-direction: column;
    min-height: 100%;
}

.settings-alert {
    margin-bottom: 16px;
}

.conflict-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 8px;
}

/* 移动端移除最大宽度限制，撑满父容器 */
.settings-view.is-narrow {
    max-width: none;
}

/* 将 Naive 表单行渲染为设置页的统一行版式 */
.settings-view :deep(.n-form-item) {
    padding: 14px 0;
    margin-bottom: 0;
    border-bottom: 1px solid var(--border-light);
}

.settings-view :deep(.n-form-item:last-child) {
    border-bottom: none;
}

.settings-view :deep(.n-form-item-label) {
    font-weight: 500;
    color: var(--text-primary);
    text-align: left;
    justify-content: flex-start;
}

.about-entry {
    /* 将关于入口推到底部 */
    margin-top: auto;
    padding-top: 24px;
    text-align: center;
}

/* 统一子组件的表单收缩和行间距，长标签与路径在自己的区域内换行 */
.settings-view :deep(.n-form-item-blank),
.settings-view :deep(.n-input-group) {
    min-width: 0;
}

/* 未使用 n-form-item 的 .setting-row（部分子组件的窄屏分支）保持统一版式 */
.settings-view :deep(.setting-row) {
    display: flex;
    align-items: flex-start;
    gap: 20px;
    padding: 15px 0;
    border-bottom: 1px solid var(--border-light);
}

.settings-view :deep(.setting-row:last-child) {
    border-bottom: none;
}

.settings-view :deep(.setting-label) {
    color: var(--text-primary);
    font-weight: 500;
}

.settings-view :deep(.setting-row .n-switch) {
    flex-shrink: 0;
}

.settings-view :deep(.setting-row .n-input-number) {
    width: 132px;
}

@media (min-width: 768px) {
    .settings-view :deep(.n-form-item) {
        display: flex;
        align-items: flex-start;
        gap: 20px;
    }

    .settings-view :deep(.n-form-item-label) {
        padding-top: 8px;
        padding-bottom: 0;
    }
}

@media (max-width: 767px) {
    .set-card {
        padding: 16px 14px;
    }

    .settings-view :deep(.n-form-item) {
        padding: 12px 0;
    }

    .set-label {
        width: 110px;
    }

    .settings-view :deep(.n-button) {
        min-height: 44px;
    }
}
</style>
