<template>
    <!--
      语音接管管线图。
      视觉方向：工业实用（wiring diagram）—— 正交走线、发丝边框、站点芯片。
      语义：实心琥珀 = 已接入，发丝虚线 = 待接入；颜色之外另用车道标签冗余表达，
      不依赖颜色单通道传递状态。
    -->
    <div class="flow">
        <div class="flow-head">
            <div class="flow-quote">{{ title }}</div>
            <div class="flow-sub">{{ subtitle }}</div>
        </div>

        <div class="flow-graph">
            <svg class="flow-canvas" viewBox="0 0 1000 500" preserveAspectRatio="xMidYMid meet" role="img"
                :aria-label="`语音接管管线：${speakerName} 的对话记录，经飞牛音乐曲库与接管链路，或被小爱自带直接播放。`">
                <!-- 主干：卡片 → 分叉点 -->
                <path class="flow-link is-live" pathLength="1" :d="links.trunk" />
                <!-- 上车道：本地曲库（本次由我们接管时才实线） -->
                <path :class="laneClass('library')" pathLength="1" :d="links.splitUpper" />
                <path :class="laneClass('library')" pathLength="1" :d="links.libraryToTakeover" />
                <path :class="laneClass('library')" pathLength="1" :d="links.takeoverToMerge" />
                <!-- 下车道：小爱自带（小爱自己放时才实线） -->
                <path :class="laneClass('native')" pathLength="1" :d="links.splitLower" />
                <path :class="laneClass('native')" pathLength="1" :d="links.nativeToMerge" />
                <!-- 汇合 → 音箱 -->
                <path class="flow-link is-live" pathLength="1" :d="links.mergeToSpeaker" />
                <circle :cx="merge.x" :cy="merge.y" r="3" class="flow-junction" />

                <!-- 车道标签：与颜色冗余，色觉障碍下仍可读 -->
                <text :x="laneLabel.x" :y="upperY - 10" class="flow-lane"
                    :class="{ 'is-active': activeLane === 'library' }">
                    {{ activeLane === 'library' ? '本次' : activeLane ? '未使用' : '' }}
                </text>
                <text :x="laneLabel.x" :y="lowerY + 19" class="flow-lane"
                    :class="{ 'is-active': activeLane === 'native' }">
                    {{ activeLane === 'native' ? '本次' : activeLane ? '未使用' : '' }}
                </text>

                <!-- 起点锁标：音箱 + 名称 -->
                <g class="flow-source">
                    <g class="flow-wave">
                        <rect :x="source.x - 18" :y="source.y - 5" width="3" height="10" rx="1.5" />
                        <rect :x="source.x - 12" :y="source.y - 9" width="3" height="18" rx="1.5" />
                        <rect :x="source.x - 6" :y="source.y - 13" width="3" height="26" rx="1.5" />
                        <rect :x="source.x - 1.5" :y="source.y - 17" width="3" height="34" rx="1.5" />
                        <rect :x="source.x + 3" :y="source.y - 13" width="3" height="26" rx="1.5" />
                        <rect :x="source.x + 9" :y="source.y - 9" width="3" height="18" rx="1.5" />
                        <rect :x="source.x + 15" :y="source.y - 5" width="3" height="10" rx="1.5" />
                    </g>
                    <text :x="source.x - 24" :y="source.y + 37" class="flow-source-name">{{ speakerName }}</text>
                </g>

                <!-- 卡片：管线上的一个站点 -->
                <foreignObject :x="card.x" :y="card.y" :width="card.w" :height="card.h">
                    <div xmlns="http://www.w3.org/1999/xhtml" class="flow-card">
                        <div class="flow-card-head">
                            <span>最近听到</span>
                            <button type="button" class="flow-card-action" :disabled="reading"
                                @click="emit('read')">{{ reading ? '读取中' : '读一次' }}</button>
                        </div>
                        <div v-if="!records.length" class="flow-card-empty">还没有读到对话</div>
                        <div v-else class="flow-card-list">
                            <div v-for="item in records" :key="item.deviceId + item.at + item.query"
                                class="flow-card-item">
                                <div class="flow-card-time">{{ clockOf(item.at) }}</div>
                                <div class="flow-card-query">{{ item.query }}</div>
                                <div class="flow-card-row">
                                    <span v-if="item.intent" class="flow-card-tag"
                                        :class="{ 'is-missed': item.libraryMissed }">
                                        {{ item.libraryMissed ? '曲库没有' : intentLabel(item.intent) }}
                                    </span>
                                    <span class="flow-card-answer">{{ answerText(item) }}</span>
                                </div>
                            </div>
                        </div>
                    </div>
                </foreignObject>

                <!-- 站点：本地曲库 / 接管 / 小爱自带 -->
                <g class="flow-station">
                    <rect :x="library.x" :y="library.y" :width="library.w" :height="library.h" rx="9"
                        class="flow-chip" />
                    <path class="flow-chip-icon" :d="folderPath" />
                    <text :x="library.x + 32" :y="library.y + 25" class="flow-chip-text">飞牛曲库</text>
                    <text :x="library.x + library.w / 2" :y="library.y + library.h + 17"
                        class="flow-chip-hint is-center">已下载的音乐</text>
                </g>

                <g class="flow-station">
                    <rect :x="takeover.x" :y="takeover.y" :width="takeover.w" :height="takeover.h" rx="8"
                        class="flow-chip is-solid" />
                    <text :x="takeover.x + takeover.w / 2" :y="takeover.y + 19"
                        class="flow-chip-text is-inverse">接管</text>
                    <text :x="takeover.x + takeover.w / 2" :y="takeover.y + takeover.h + 16"
                        class="flow-chip-hint is-center">播放控制</text>
                </g>

                <g class="flow-station">
                    <rect :x="native.x" :y="native.y" :width="native.w" :height="native.h" rx="9"
                        class="flow-chip" />
                    <text :x="native.x + 16" :y="native.y + 26" class="flow-chip-glyph">小</text>
                    <text :x="native.x + 38" :y="native.y + 25" class="flow-chip-text">小爱自带</text>
                    <text :x="native.x + native.w / 2" :y="native.y + native.h + 17"
                        class="flow-chip-hint is-center">不接管</text>
                </g>

                <!-- 终点：音响 -->
                <g class="flow-target">
                    <rect :x="target.x - 12" :y="target.y - 18" width="24" height="36" rx="8"
                        class="flow-speaker" />
                    <circle :cx="target.x" :cy="target.y - 6" r="4" class="flow-cone" />
                    <line :x1="target.x - 5.5" :y1="target.y + 6" :x2="target.x + 5.5" :y2="target.y + 6"
                        class="flow-slit" />
                    <line :x1="target.x - 5.5" :y1="target.y + 11" :x2="target.x + 1" :y2="target.y + 11"
                        class="flow-slit" />
                    <text :x="target.x" :y="target.y + 40" class="flow-target-name">{{ speakerName }}</text>
                    <text :x="target.x" :y="target.y + 56" class="flow-chip-hint is-center">出声</text>
                </g>
            </svg>
        </div>

        <p class="flow-foot">实线为本次实际走的链路，虚线为未使用；曲目来自飞牛音乐曲库。</p>
    </div>
</template>

<script setup lang="ts">
import { computed } from 'vue'
import type { HeardRecord } from '../../api/xiaomi'

const props = defineProps<{
    record: HeardRecord | null
    records: HeardRecord[]
    enabled: boolean
    linked: boolean
    speakerName: string
    reading: boolean
}>()

const emit = defineEmits<{ (event: 'read'): void }>()

/* ── 版面栅格 ──────────────────────────────────────────
   左：音箱锁标 + 卡片站点；右：两条水平车道汇合后接入音箱。
   所有连接都是正交走线，拐角统一 18 半径，避免随手曲线。 */
const source = { x: 82, y: 44 }
const card = { x: 40, y: 100, w: 232, h: 340 }
const busX = 330
const upperY = 160
const lowerY = 380
const library = { x: 372, y: upperY - 20, w: 132, h: 40 }
const takeover = { x: 540, y: upperY - 14, w: 76, h: 28 }
const native = { x: 372, y: lowerY - 20, w: 132, h: 40 }
const merge = { x: 792, y: 270 }
const target = { x: 872, y: 270 }
const laneLabel = { x: 334 }

const links = {
    // 主干：从卡片右缘水平推进到分叉母线
    trunk: `M ${card.x + card.w} ${merge.y} H ${busX - 18}`,
    splitUpper: `M ${busX - 18} ${merge.y} Q ${busX} ${merge.y} ${busX} ${merge.y - 18} V ${upperY + 18} Q ${busX} ${upperY} ${busX + 18} ${upperY} H ${library.x}`,
    splitLower: `M ${busX - 18} ${merge.y} Q ${busX} ${merge.y} ${busX} ${merge.y + 18} V ${lowerY - 18} Q ${busX} ${lowerY} ${busX + 18} ${lowerY} H ${library.x}`,
    libraryToTakeover: `M ${library.x + library.w} ${upperY} H ${takeover.x}`,
    takeoverToMerge: `M ${takeover.x + takeover.w} ${upperY} H ${merge.x - 18} Q ${merge.x} ${upperY} ${merge.x} ${upperY + 18} V ${merge.y}`,
    nativeToMerge: `M ${library.x + library.w} ${lowerY} H ${merge.x - 18} Q ${merge.x} ${lowerY} ${merge.x} ${lowerY - 18} V ${merge.y}`,
    mergeToSpeaker: `M ${merge.x} ${merge.y} H ${target.x - 16}`,
}

/** 曲库芯片里的细线文件夹：15×12，圆角 3，带一个折角标签。 */
const folderPath = computed(() => {
    const x = library.x + 9
    const y = library.y + 15
    return [
        `M ${x} ${y + 3}`,
        `Q ${x} ${y} ${x + 3} ${y}`,
        `H ${x + 7}`,
        `Q ${x + 8.4} ${y} ${x + 9.4} ${y + 1.4}`,
        `L ${x + 10.6} ${y + 3}`,
        `H ${x + 12}`,
        `Q ${x + 15} ${y + 3} ${x + 15} ${y + 6}`,
        `V ${y + 9}`,
        `Q ${x + 15} ${y + 12} ${x + 12} ${y + 12}`,
        `H ${x + 3}`,
        `Q ${x} ${y + 12} ${x} ${y + 9}`,
        'Z',
    ].join(' ')
})

/** 本次走的是哪条车道：我们接管记为 library，小爱自己放记为 native。 */
const activeLane = computed<'library' | 'native' | ''>(() => {
    const record = props.record
    if (!record) return ''
    if (record.playedByUs) return 'library'
    if (record.audio) return 'native'
    return ''
})

/** 走过的车道画实线，没走的留虚线；还没消息时两条都保持虚线。 */
function laneClass(lane: 'library' | 'native'): string {
    return activeLane.value === lane ? 'flow-link is-live' : 'flow-link is-pending';
}

const speakerName = computed(() => props.speakerName || '小爱音箱')

const title = computed(() => {
    const record = props.record
    if (!record) return '等待语音'
    return `「${record.query}」`
})

/**
 * 副标题与车道高亮必须同源：一条记录可能同时满足「小爱答了 AUDIO」和「我们接管成功」
 * （小爱先应了一声，随后被我们顶掉），两处各判一套就会出现"文案说小爱、图里亮曲库"。
 */
const subtitle = computed(() => {
    if (!props.linked) return '先关联小米账号，才有对话记录可读'
    if (!props.enabled) return '语音接管已关闭，不会读取对话'
    if (!props.record) return '正在等待音箱上的语音指令'
    if (activeLane.value === 'library') return '本次由飞牛曲库接管播放'
    if (activeLane.value === 'native') return '小爱已自行播放，走的是「小爱自带」这条路'
    return '仅语音回答，未触发播放'
})

/** 被我们接管的那条，小爱原来的回答已经不作数了。 */
function answerText(item: HeardRecord): string {
    if (item.playedByUs) return '已由曲库播放'
    if (item.libraryMissed) return '曲库没有，交给小爱'
    if (item.answer) return item.answer
    return item.audio ? '开始播放' : '无回答'
}

function intentLabel(intent: NonNullable<HeardRecord['intent']>): string {
    if (intent.kind === 'song') {
        return intent.artist ? `点歌 · ${intent.artist} ${intent.title}` : `点歌 · ${intent.title}`
    }
    if (intent.kind === 'artist') return `歌手 · ${intent.artist}`
    if (intent.kind === 'random') return '随机播放'
    if (intent.kind === 'playlist') return `歌单 · ${intent.title || '随机'}`
    if (intent.kind === 'control') return `控制 · ${intent.control}`
    return ''
}

function clockOf(at: number): string {
    if (!at) return '--:--'
    const date = new Date(at)
    const pad = (value: number) => String(value).padStart(2, '0')
    return `${pad(date.getHours())}:${pad(date.getMinutes())}`
}
</script>

<style scoped>
.flow {
    display: flex;
    flex-direction: column;
    height: 100%;
    padding-top: 8px;
}

/* ── 标题区 ─────────────────────────────────────────── */
.flow-head {
    padding: 0 2px 8px;
}

.flow-quote {
    font-size: 19px;
    font-weight: 600;
    letter-spacing: 0.01em;
    color: #1c1c16;
}

.flow-sub {
    margin-top: 4px;
    font-size: 11.5px;
    color: #6f6a5c;
}

/* ── 画布 ───────────────────────────────────────────── */
.flow-graph {
    position: relative;
    flex: 1;
    min-height: 0;
}

.flow-canvas {
    width: 100%;
    height: 100%;
}

/* ── 连接线 ─────────────────────────────────────────── */
.flow-link {
    fill: none;
    stroke-linecap: round;
    stroke-linejoin: round;
}

/* 待接入：发丝虚线，颜色压得很淡，退到背景层 */
.flow-link.is-pending {
    stroke: #d8cfb9;
    stroke-width: 1.4;
    stroke-dasharray: 4 5;
}

/* 已接入：实心琥珀 + 等高线式描边，是画面的唯一强调色 */
.flow-link.is-live {
    stroke: #a5772f;
    stroke-width: 2;
    stroke-dasharray: 1;
    stroke-dashoffset: 1;
}

@media (prefers-reduced-motion: no-preference) {
    .flow-link.is-live {
        animation: flow-draw 720ms cubic-bezier(0.16, 1, 0.3, 1) forwards;
    }

    .flow-station,
    .flow-target,
    .flow-source,
    .flow-card {
        animation: flow-rise 420ms cubic-bezier(0.16, 1, 0.3, 1) backwards;
    }

    .flow-source {
        animation-delay: 40ms;
    }

    .flow-card {
        animation-delay: 90ms;
    }
}

@media (prefers-reduced-motion: reduce) {
    .flow-link.is-live {
        stroke-dashoffset: 0;
    }
}

@keyframes flow-draw {
    to {
        stroke-dashoffset: 0;
    }
}

@keyframes flow-rise {
    from {
        opacity: 0;
        transform: translateY(6px);
    }

    to {
        opacity: 1;
        transform: none;
    }
}

.flow-junction {
    fill: #a5772f;
}

.flow-lane {
    font-family: ui-monospace, "SFMono-Regular", Menlo, monospace;
    font-size: 9.5px;
    letter-spacing: 0.14em;
    fill: #b3ac9b;
}

.flow-lane.is-active {
    font-weight: 600;
    fill: #a5772f;
}

/* ── 站点芯片 ───────────────────────────────────────── */
.flow-chip {
    fill: #fff;
    stroke: #e0d8c6;
    stroke-width: 1;
}

.flow-chip.is-solid {
    fill: #1c1c16;
    stroke: #1c1c16;
}

.flow-chip-glyph {
    font-size: 13px;
    font-weight: 500;
    fill: #a5772f;
}

/* 曲库用细线文件夹，跟整体线稿风格一致 */
.flow-chip-icon {
    fill: none;
    stroke: #a5772f;
    stroke-width: 1.4;
    stroke-linejoin: round;
}

.flow-chip-text {
    font-size: 12.5px;
    fill: #1c1c16;
}

.flow-chip-text.is-inverse {
    font-size: 12px;
    fill: #f1ece0;
    text-anchor: middle;
}

.flow-chip-hint {
    font-size: 9.5px;
    fill: #8a8272;
}

.flow-chip-hint.is-center {
    text-anchor: middle;
}

/* ── 两端 ───────────────────────────────────────────── */
.flow-wave rect {
    fill: #a5772f;
}

.flow-source-name {
    font-size: 12px;
    font-weight: 500;
    fill: #1c1c16;
}

.flow-speaker {
    fill: none;
    stroke: #9a9280;
    stroke-width: 1.5;
}

.flow-cone {
    fill: none;
    stroke: #a5772f;
    stroke-width: 1.5;
}

.flow-slit {
    stroke: #a9a292;
    stroke-width: 1.5;
    stroke-linecap: round;
}

.flow-target-name {
    font-size: 11.5px;
    font-weight: 500;
    fill: #1c1c16;
    text-anchor: middle;
}

/* ── 卡片 ───────────────────────────────────────────── */
.flow-card {
    display: flex;
    flex-direction: column;
    height: 100%;
    padding: 12px 13px;
    font-family: inherit;
    background: #fff;
    border: 1px solid #e7e1d2;
    border-radius: 12px;
    box-shadow: 0 2px 10px rgba(28, 28, 22, 0.05);
}

.flow-card-head {
    display: flex;
    flex-shrink: 0;
    align-items: baseline;
    justify-content: space-between;
    padding-bottom: 8px;
    font-size: 12px;
    font-weight: 600;
    color: #1c1c16;
    border-bottom: 1px solid #efe9db;
}

.flow-card-action {
    padding: 0;
    font-family: inherit;
    font-size: 11px;
    color: #a5772f;
    cursor: pointer;
    background: none;
    border: none;
    border-bottom: 1px solid transparent;
    transition: border-color 160ms ease-out;
}

.flow-card-action:hover:not(:disabled) {
    border-bottom-color: currentcolor;
}

.flow-card-action:disabled {
    color: #8a8272;
    cursor: default;
}

.flow-card-action:focus-visible {
    outline: 2px solid #a5772f;
    outline-offset: 2px;
}

.flow-card-empty {
    padding-top: 10px;
    font-size: 11px;
    color: #8a8272;
}

.flow-card-list {
    flex: 1;
    min-height: 0;
    padding-right: 2px;
    padding-bottom: 6px;
    overflow-y: auto;
    scrollbar-width: thin;
    scrollbar-color: #ded7c5 transparent;
    scrollbar-gutter: stable;
    mask-image: linear-gradient(to bottom, #000 calc(100% - 26px), transparent);
}

.flow-card-list::-webkit-scrollbar {
    width: 4px;
}

.flow-card-list::-webkit-scrollbar-thumb {
    background: #ded7c5;
    border-radius: 2px;
}

.flow-card-item {
    padding: 6px 0;
    border-bottom: 1px dashed #efe9db;
}

.flow-card-item:last-child {
    border-bottom: none;
}

.flow-card-time {
    font-family: ui-monospace, "SFMono-Regular", Menlo, monospace;
    font-size: 9.5px;
    letter-spacing: 0.02em;
    color: #8a8272;
}

.flow-card-query {
    margin-top: 1px;
    overflow: hidden;
    font-size: 11.5px;
    line-height: 1.45;
    color: #1c1c16;
    text-overflow: ellipsis;
    white-space: nowrap;
}

.flow-card-row {
    display: flex;
    gap: 6px;
    align-items: baseline;
    margin-top: 2px;
    min-width: 0;
}

.flow-card-tag {
    flex-shrink: 0;
    padding: 0 5px;
    font-size: 9px;
    line-height: 1.6;
    color: #a5772f;
    background: #faf3e2;
    border-radius: 4px;
}

/* 曲库没有：换成中性灰，别和「已由曲库播放」混淆 */
.flow-card-tag.is-missed {
    color: #8a8272;
    background: #efeade;
}

.flow-card-answer {
    overflow: hidden;
    font-size: 10px;
    color: #8a8272;
    text-overflow: ellipsis;
    white-space: nowrap;
}

/* ── 页脚 ───────────────────────────────────────────── */
.flow-foot {
    padding: 9px 2px 2px;
    margin: 4px 0 0;
    font-size: 10.5px;
    line-height: 1.6;
    color: #6f6a5c;
    border-top: 1px solid #efe9db;
}
</style>
