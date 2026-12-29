<template>
    <n-form-item label="FFmpeg 路径">
        <div class="ffmpeg-field">
            <n-input :value="settingsStore.settings.ffmpegPath ?? ''"
                @update:value="(val) => (settingsStore.settings.ffmpegPath = val)"
                placeholder="留空则自动在 PATH 中查找 ffmpeg" />
            <div class="ffmpeg-help">
                解析抖音、快手、小红书、微博、西瓜等视频链接时，若平台只提供带音轨的视频流，
                需要 ffmpeg 提取纯音频并删除临时视频；有独立音频流时无需此工具。
            </div>
        </div>
    </n-form-item>
</template>

<script setup lang="ts">
import { NFormItem, NInput } from 'naive-ui'
import { useSettingsStore } from '../../stores/settingsStore'

const settingsStore = useSettingsStore()
</script>

<style scoped>
.ffmpeg-field {
    width: 100%;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
}

.ffmpeg-help {
    font-size: 12px;
    color: var(--color-text-secondary);
    line-height: 1.6;
}
</style>
