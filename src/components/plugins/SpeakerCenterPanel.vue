<template>
    <n-modal :show="show" preset="card" :bordered="false" class="speaker-center"
        style="width: 1040px; max-width: 96vw" @update:show="(value: boolean) => emit('update:show', value)">
        <template #header>
            <div class="sc-head">
                <div class="sc-title">小米音响</div>
                <div class="sc-sub">关联账号、读出账号里的音箱、决定每一台怎么用</div>
            </div>
        </template>

        <div class="sc-body">
            <div class="sc-tabs">
                <button type="button" class="sc-tab" :class="{ 'is-active': tab === 'account' }"
                    @click="tab = 'account'">账号设置</button>
                <button type="button" class="sc-tab" :class="{ 'is-active': tab === 'voice' }"
                    @click="tab = 'voice'">
                    语音识别设置
                    <span class="sc-tab-hint">{{ form.enabled ? '已开启' : '已关闭' }}</span>
                </button>
                <button type="button" class="sc-tab" :class="{ 'is-active': tab === 'flow' }"
                    @click="tab = 'flow'">
                    流程
                    <span class="sc-tab-hint">{{ records.length ? '实时' : '待数据' }}</span>
                </button>
            </div>

            <div class="sc-scroll">
                <!-- 一、账号设置 -->
                <template v-if="tab === 'account'">
                    <!-- 未关联：扫码 -->
                    <template v-if="!account.linked">
                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">关联小米账号</div>
                                <div class="sc-row-desc">
                                    用绑定了小爱音箱的那个小米账号扫码。密码不经过本服务，凭据只存在本机
                                    <code>data/private</code>，页面上看不到任何令牌。
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <n-button type="primary" :loading="starting" @click="startQr">
                                    {{ qr && qr.state === 'pending' ? '重新生成' : '生成二维码' }}
                                </n-button>
                            </div>
                        </div>

                        <div class="sc-qr">
                            <div class="sc-qr-box">
                                <img v-if="qrImageVisible" :src="qr?.imageDataUrl" alt="小米登录二维码" />
                                <div v-else class="sc-qr-empty">
                                    <n-spin v-if="starting" size="small" />
                                    <span v-else>点右上角按钮生成</span>
                                </div>
                            </div>
                            <ol class="sc-qr-steps">
                                <li>手机打开 <strong>米家 App</strong>，首页右上角 <strong>+</strong> → <strong>扫一扫</strong></li>
                                <li>扫描左边二维码，在手机上点 <strong>确认登录</strong></li>
                                <li>账号不对也能登录成功，但会读不到音箱——请确认这个账号绑了小爱</li>
                            </ol>
                        </div>

                        <div class="sc-qr-meta">
                            <template v-if="qr && qr.state === 'pending'">
                                <span>二维码 {{ countdown }} 秒后过期</span>
                                <button class="sc-link" type="button" :disabled="starting" @click="startQr">换一张</button>
                            </template>
                            <span v-else-if="qr && qr.state === 'confirming'">已确认，正在换取音箱服务令牌…</span>
                            <span v-else-if="qrError" class="is-error">{{ qrError }}</span>
                            <span v-else>还没有生成二维码</span>
                        </div>
                    </template>

                    <!-- 已关联：音箱列表 -->
                    <template v-else>
                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">已关联 {{ account.userId || '小米账号' }}</div>
                                <div class="sc-row-desc">
                                    {{ speakers.length }} 台音箱 · 接管 {{ takeoverCount }} 台 ·
                                    {{ relinkWarning ? '令牌已失效，需要重新扫码' : '令牌正常' }}
                                    <template v-if="state?.lastSync"> · 最近读取 {{ syncText }}</template>
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <n-button quaternary size="small" :loading="syncing" @click="resync()">重新读取</n-button>
                                <n-button quaternary size="small" @click="unlink">解除关联</n-button>
                            </div>
                        </div>

                        <div v-if="loading" class="sc-center"><n-spin size="small" /></div>
                        <div v-else-if="!speakers.length" class="sc-empty">
                            <div class="sc-row-title">账号下没有读到小爱音箱</div>
                            <div class="sc-row-desc">
                                常见原因：这个小米账号没绑音箱、音箱在别的账号下，或者米家 App 里没有「小爱音箱」设备。
                            </div>
                        </div>
                        <div v-else class="sc-speakers">
                            <div v-for="speaker in speakers" :key="speaker.deviceId" class="sc-speaker">
                                <div class="sc-speaker-main">
                                    <span class="sc-dot" :class="{ 'is-online': speaker.online }" />
                                    <div>
                                        <div class="sc-speaker-name">{{ speaker.displayName }}</div>
                                        <div class="sc-speaker-meta">{{ metaText(speaker) }}</div>
                                    </div>
                                </div>
                                <div class="sc-segmented">
                                    <button v-for="option in modeOptions" :key="option.value" type="button"
                                        :class="{ 'is-active': speaker.mode === option.value }"
                                        :title="option.hint" @click="changeMode(speaker, option.value)">
                                        {{ option.label }}
                                    </button>
                                </div>
                            </div>
                        </div>

                        <p class="sc-foot">
                            <strong>观察</strong>只读音箱状态、不出声，适合先看两天；<strong>接管</strong>才允许推送与打断小爱。
                            一台音箱同一时间只能有一个控制方，接管前请先让其它程序放开它。
                        </p>
                    </template>
                </template>

                <!-- 二、语音识别设置 -->
                <template v-else-if="tab === 'voice'">
                    <div v-if="!account.linked" class="sc-empty">
                        <div class="sc-row-title">语音识别需要先关联小米账号</div>
                        <div class="sc-row-desc">
                            识别的内容来自音箱的对话记录，没有账号就读不到任何一台音箱。
                        </div>
                        <div class="sc-empty-action">
                            <n-button size="small" @click="tab = 'account'">去关联账号</n-button>
                        </div>
                    </div>

                    <template v-else>
                        <div class="sc-status">
                            <span class="sc-status-dot" :class="{ 'is-on': form.enabled, 'is-sleep': sleepingNow }" />
                            <span>{{ listeningStatus }}</span>
                            <span v-if="!speakers.length" class="is-warn">· 没有处于观察或接管的音箱，不会读取</span>
                        </div>

                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">语音接管</div>
                                <div class="sc-row-desc">
                                    开启后按下面的间隔读音箱的对话记录；关掉就完全不读，也不占小米接口。
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <span class="sc-slot-switch">
                                    <n-switch :value="form.enabled"
                                        @update:value="(value: boolean) => update('enabled', value)" />
                                </span>
                                <span class="sc-slot-box" />
                            </div>
                        </div>

                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">轮询间隔</div>
                                <div class="sc-row-desc">醒着时的读取间隔（1–30 秒）。越短越灵敏，也越容易被小米限流。</div>
                            </div>
                            <div class="sc-row-control">
                                <span class="sc-slot-switch" />
                                <span class="sc-slot-box">
                                    <CountStepper :model-value="form.intervalSecs" :min="1" :max="30" :step="1"
                                        @update:model-value="updateInterval" />
                                    <span class="sc-unit">秒</span>
                                </span>
                            </div>
                        </div>

                        <div class="sc-row is-parent">
                            <div class="sc-row-text">
                                <div class="sc-row-title">休眠模式</div>
                                <div class="sc-row-desc">
                                    安静这么久之后进入休眠，改用下面的休眠间隔，避免整夜空转。
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <span class="sc-slot-switch">
                                    <n-switch :value="form.idleSlowdown"
                                        @update:value="(value: boolean) => update('idleSlowdown', value)" />
                                </span>
                                <span class="sc-slot-box">
                                    <CountStepper :model-value="form.idleAfterSecs" :min="10" :max="600" :step="10"
                                        :disabled="!form.idleSlowdown"
                                        @update:model-value="(value: number) => update('idleAfterSecs', value)" />
                                    <span class="sc-unit">秒</span>
                                </span>
                            </div>
                        </div>

                        <div class="sc-row is-child">
                            <div class="sc-row-text">
                                <div class="sc-row-title">休眠间隔</div>
                                <div class="sc-row-desc">休眠时的读取间隔，必须大于轮询间隔。</div>
                            </div>
                            <div class="sc-row-control">
                                <span class="sc-slot-switch" />
                                <span class="sc-slot-box">
                                    <n-select :value="form.idleIntervalSecs" :options="idleOptions" size="small"
                                        style="width: 104px" :disabled="!form.idleSlowdown"
                                        @update:value="(value: number) => update('idleIntervalSecs', value)" />
                                </span>
                            </div>
                        </div>

                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">限流等待间隔</div>
                                <div class="sc-row-desc">
                                    任意一台音箱被小米拒绝，所有音箱一起等这么久再重试；继续轮询只会让等待越来越长。
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <span class="sc-slot-switch">
                                    <n-switch :value="form.respectRateLimit"
                                        @update:value="(value: boolean) => update('respectRateLimit', value)" />
                                </span>
                                <span class="sc-slot-box">
                                    <CountStepper :model-value="form.backoffSecs" :min="10" :max="600" :step="10"
                                        :disabled="!form.respectRateLimit"
                                        @update:model-value="(value: number) => update('backoffSecs', value)" />
                                    <span class="sc-unit">秒</span>
                                </span>
                            </div>
                        </div>

                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">语音记录读取</div>
                                <div class="sc-row-desc">每次拉多少条语音记录（1–20）。条数越多单次响应越大，一般 5 条够用。</div>
                            </div>
                            <div class="sc-row-control">
                                <span class="sc-slot-switch" />
                                <span class="sc-slot-box">
                                    <CountStepper :model-value="form.limit" :min="1" :max="20" :step="1"
                                        @update:model-value="(value: number) => update('limit', value)" />
                                </span>
                            </div>
                        </div>

                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">手动点歌</div>
                                <div class="sc-row-desc">
                                    从本地曲库挑一首推给音箱，验证接管链路是否通。留空则随机取一首。
                                    <template v-if="playReport">
                                        <br />
                                        <span :class="playReport.ok ? 'is-ok' : 'is-bad'">
                                            {{ playReport.ok ? '✓' : '×' }} {{ playReport.message }}
                                            <template v-if="playReport.file"> · {{ playReport.file }}</template>
                                            <template v-if="playReport.totalMs"> · {{ playReport.totalMs }}ms</template>
                                        </span>
                                    </template>
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <n-input :value="playKeyword" size="small" placeholder="歌名或歌手"
                                    style="width: 120px" @update:value="(value: string) => (playKeyword = value)" />
                                <n-button size="small" :loading="playing" @click="tryPlay">试播</n-button>
                            </div>
                        </div>

                        <div class="sc-row">
                            <div class="sc-row-text">
                                <div class="sc-row-title">夜间停读</div>
                                <div class="sc-row-desc">
                                    这个时段内完全不请求小米接口，连轮询都不发起。结束时间小于开始时间表示跨零点，
                                    例如 23:00 → 07:30。
                                </div>
                            </div>
                            <div class="sc-row-control is-wide">
                                <n-switch :value="form.sleepEnabled"
                                    @update:value="(value: boolean) => update('sleepEnabled', value)" />
                                <n-time-picker :formatted-value="form.sleepStart" value-format="HH:mm" format="HH:mm"
                                    size="small" style="width: 100px" :disabled="!form.sleepEnabled"
                                    @update:formatted-value="(value: string | null) => update('sleepStart', value || '23:00')" />
                                <span class="sc-unit">至</span>
                                <n-time-picker :formatted-value="form.sleepEnd" value-format="HH:mm" format="HH:mm"
                                    size="small" style="width: 100px" :disabled="!form.sleepEnabled"
                                    @update:formatted-value="(value: string | null) => update('sleepEnd', value || '07:30')" />
                            </div>
                        </div>

                    </template>
                </template>

                <!-- 三、流程 -->
                <template v-else>
                    <VoiceFlow :record="records[0] ?? null" :records="records" :enabled="form.enabled"
                        :linked="account.linked" :speaker-name="speakers[0]?.displayName ?? ''"
                        :reading="reading" @read="readNow" />
                </template>
            </div>
        </div>

        <template #footer>
            <div class="sc-actions">
                <n-button type="primary" @click="emit('update:show', false)">关闭</n-button>
            </div>
        </template>
    </n-modal>
</template>

<script setup lang="ts">
import { computed, onUnmounted, reactive, ref, watch } from 'vue'
import { NButton, NInput, NModal, NSelect, NSpin, NSwitch, NTimePicker, useDialog, useMessage } from 'naive-ui'
import CountStepper from './CountStepper.vue'
import VoiceFlow from './VoiceFlow.vue'
import {
    cancelXiaomiQr,
    fetchListening,
    fetchXiaomi,
    fetchXiaomiQr,
    playSong,
    readHeardNow,
    saveListening,
    setSpeakerMode,
    startXiaomiQr,
    syncXiaomi,
    unlinkXiaomi,
    type HeardRecord,
    type ListeningSettings,
    type PlayReport,
    type ListeningView,
    type SpeakerMode,
    type XiaomiQr,
    type XiaomiSpeaker,
    type XiaomiState,
} from '../../api/xiaomi'

const props = defineProps<{ show: boolean }>()
const emit = defineEmits<{ (event: 'update:show', value: boolean): void; (event: 'changed'): void }>()

const message = useMessage()
const dialog = useDialog()

const modeOptions: { value: SpeakerMode; label: string; hint: string }[] = [
    { value: 'off', label: '不接入', hint: '只出现在列表里，不读也不推' },
    { value: 'observe', label: '观察', hint: '只读音箱状态，不出声' },
    { value: 'takeover', label: '接管', hint: '允许把歌推上去并打断小爱' },
]

const loading = ref(false)
const starting = ref(false)
const syncing = ref(false)
const reading = ref(false)
const playing = ref(false)
const playKeyword = ref('')
const playReport = ref<PlayReport | null>(null)
/** 顶部导航：账号设置 / 语音识别设置。 */
const tab = ref<'account' | 'voice' | 'flow'>('account')
const state = ref<XiaomiState | null>(null)
const qr = ref<XiaomiQr | null>(null)
const qrError = ref('')
const now = ref(Date.now())
const listening = ref<ListeningView | null>(null)

/** 与后端默认值一致；打开面板时用服务端返回值覆盖。 */
const form = reactive<ListeningSettings>({
    enabled: false,
    intervalSecs: 1,
    idleSlowdown: true,
    idleAfterSecs: 60,
    idleIntervalSecs: 6,
    respectRateLimit: true,
    backoffSecs: 60,
    limit: 5,
    sleepEnabled: false,
    sleepStart: '23:00',
    sleepEnd: '07:30',
})

/** 放慢间隔的固定档位，与后端校验保持一致。 */
const IDLE_INTERVALS = [6, 10, 15, 20, 30]

let timer: number | undefined
let listenTimer: number | undefined
let saveTimer: number | undefined
let polls = 0
let busy = false

const account = computed(() => state.value?.account ?? { linked: false })
const speakers = computed<XiaomiSpeaker[]>(() => state.value?.speakers ?? [])
const takeoverCount = computed(() => speakers.value.filter((item) => item.mode === 'takeover').length)
const relinkWarning = computed(() => Boolean(account.value.relinkRequired))
const qrImageVisible = computed(
    () => Boolean(qr.value?.imageDataUrl) && qr.value?.state === 'pending',
)
const countdown = computed(() => {
    if (!qr.value) return 0
    return Math.max(0, Math.round((qr.value.expiresAt - now.value) / 1000))
})
const syncText = computed(() => {
    const last = state.value?.lastSync ?? account.value.lastSync
    if (!last) return '尚未读取'
    const date = new Date(last.at)
    const pad = (value: number) => String(value).padStart(2, '0')
    const label = last.outcome === 'ok' ? `${last.count} 台` : last.outcome === 'empty' ? '没有音箱' : '读取失败'
    return `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())} · ${label}`
})

const records = computed<HeardRecord[]>(() => listening.value?.records ?? [])
/** 只列出比正常间隔大的档位：等于或小于正常间隔时「放慢」没有意义。 */
const idleOptions = computed(() =>
    IDLE_INTERVALS.filter((seconds) => seconds > form.intervalSecs).map((seconds) => ({
        label: `${seconds} 秒`,
        value: seconds,
    })),
)
const sleepingNow = computed(() => Boolean(listening.value?.state.sleeping))
const listeningStatus = computed(() => {
    const status = listening.value?.state
    if (!form.enabled) return '未开启'
    if (!status) return '等待中'
    const nowMs = now.value
    if (status.sleeping) {
        return `夜间停读中，${clockOf(status.sleepUntil)} 恢复`
    }
    if (status.backoffUntil && status.backoffUntil > nowMs) {
        return `退避中 ${Math.ceil((status.backoffUntil - nowMs) / 1000)} 秒`
    }
    if (status.lastError) return '上次读取失败'
    if (status.nextAt && status.nextAt > nowMs) {
        return `下次 ${Math.ceil((status.nextAt - nowMs) / 1000)} 秒后`
    }
    return '等待中'
})

watch(
    () => props.show,
    async (visible) => {
        if (!visible) {
            stopTicking()
            stopListening()
            return
        }
        qrError.value = ''
        tab.value = 'account'
        await loadState()
        if (account.value.linked) {
            // 打开就顺手刷一次音箱在线状态，不弹提示。
            await resync(true)
            await loadListening()
            startListening()
        }
    },
)

onUnmounted(() => {
    stopTicking()
    stopListening()
    if (saveTimer) clearTimeout(saveTimer)
})

async function loadListening() {
    try {
        const data = await fetchListening()
        listening.value = data
        Object.assign(form, data.settings)
    } catch (error) {
        console.warn('读取听歌识别状态失败', error)
    }
}

function startListening() {
    stopListening()
    listenTimer = window.setInterval(() => {
        now.value = Date.now()
        void fetchListening()
            .then((data) => {
                listening.value = data
            })
            .catch(() => undefined)
    }, 3000)
}

function stopListening() {
    if (listenTimer !== undefined) {
        clearInterval(listenTimer)
        listenTimer = undefined
    }
}

/** 改动先本地生效，400ms 内合并成一次保存。 */
function update<K extends keyof ListeningSettings>(key: K, value: ListeningSettings[K]) {
    form[key] = value
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = window.setTimeout(() => void savePolling(), 400)
}

/** 改正常间隔时顺手把放慢间隔顶到下一个可用档位，免得触发校验报错。 */
function updateInterval(value: number) {
    const next = Math.min(30, Math.max(1, Math.round(value)))
    form.intervalSecs = next
    if (form.idleIntervalSecs <= next) {
        form.idleIntervalSecs = IDLE_INTERVALS.find((seconds) => seconds > next) ?? 30
    }
    if (saveTimer) clearTimeout(saveTimer)
    saveTimer = window.setTimeout(() => void savePolling(), 400)
}

async function savePolling() {
    try {
        const saved = await saveListening({ ...form })
        Object.assign(form, saved)
    } catch (error) {
        // 组合非法（例如放慢间隔小于正常间隔）时回滚到服务端值。
        message.error(errorText(error))
        await loadListening()
    }
}

/** 手动点歌：顺便把服务地址记下，语音点歌会复用它。 */
async function tryPlay() {
    playing.value = true
    try {
        playReport.value = await playSong(playKeyword.value.trim(), speakers.value[0]?.deviceId)
        if (playReport.value.ok) message.success('已在音箱上播放')
        else message.error(playReport.value.message)
    } catch (error) {
        message.error(errorText(error))
    } finally {
        playing.value = false
    }
}

async function readNow() {
    reading.value = true
    try {
        const result = await readHeardNow()
        if (!result.ok) {
            message.error(result.message || '读取失败')
            return
        }
        await loadListening()
        message.success('已读一次')
    } catch (error) {
        message.error(errorText(error))
    } finally {
        reading.value = false
    }
}

function clockOf(at: number): string {
    if (!at) return '--:--'
    const date = new Date(at)
    const pad = (value: number) => String(value).padStart(2, '0')
    return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

async function loadState() {
    loading.value = true
    try {
        const data = await fetchXiaomi()
        state.value = data
        qr.value = data.qr
        if (data.qr?.state === 'pending') startTicking()
    } catch (error) {
        message.error(errorText(error))
    } finally {
        loading.value = false
    }
}

async function startQr() {
    starting.value = true
    qrError.value = ''
    try {
        const result = await startXiaomiQr()
        if (!result.ok) {
            qrError.value = result.message || '申请二维码失败'
            message.error(qrError.value)
            return
        }
        qr.value = result.qr ?? null
        now.value = Date.now()
        polls = 0
        startTicking()
    } catch (error) {
        qrError.value = errorText(error)
        message.error(qrError.value)
    } finally {
        starting.value = false
    }
}

function startTicking() {
    stopTicking()
    timer = window.setInterval(tick, 1000)
}

function stopTicking() {
    if (timer !== undefined) {
        clearInterval(timer)
        timer = undefined
    }
}

async function tick() {
    now.value = Date.now()
    const currentQr = qr.value
    if (!currentQr) {
        stopTicking()
        return
    }
    if (currentQr.state !== 'pending' && currentQr.state !== 'confirming') {
        stopTicking()
        return
    }
    polls += 1
    if (polls % 2 !== 0 || busy) return
    busy = true
    try {
        const next = await fetchXiaomiQr()
        if (!next) return
        qr.value = next
        if (next.state === 'linked') {
            stopTicking()
            message.success('小米账号已关联')
            await loadState()
            await loadListening()
            startListening()
            emit('changed')
        } else if (next.state === 'failed' || next.state === 'expired') {
            stopTicking()
            qrError.value = next.error || '二维码已失效，请重新生成'
        }
    } catch (error) {
        // 轮询失败不打断流程，下一拍再试。
        console.warn('轮询小米二维码失败', error)
    } finally {
        busy = false
    }
}

/** quiet 为真时不弹提示，用于打开面板时的静默刷新。 */
async function resync(quiet = false) {
    syncing.value = true
    try {
        const report = await syncXiaomi()
        await loadState()
        if (quiet) return
        if (report.outcome === 'ok') message.success(`读出 ${report.count} 台音箱`)
        else if (report.outcome === 'empty') message.warning('账号下没有小爱音箱')
        else message.error(report.error || '读取失败')
    } catch (error) {
        if (!quiet) message.error(errorText(error))
    } finally {
        syncing.value = false
    }
}

async function changeMode(speaker: XiaomiSpeaker, mode: SpeakerMode) {
    if (speaker.mode === mode) return
    try {
        state.value = await setSpeakerMode(speaker.deviceId, mode)
        emit('changed')
    } catch (error) {
        message.error(errorText(error))
    }
}

function unlink() {
    dialog.warning({
        title: '解除小米关联',
        content: '本机保存的小米凭据会被删除，音箱模式设置保留。之后可以重新扫码关联。',
        positiveText: '解除关联',
        negativeText: '取消',
        onPositiveClick: async () => {
            try {
                await unlinkXiaomi()
                await cancelXiaomiQr().catch(() => undefined)
                stopListening()
                listening.value = null
                qr.value = null
                await loadState()
                emit('changed')
                message.success('已解除关联')
            } catch (error) {
                message.error(errorText(error))
            }
        },
    })
}

function errorText(error: unknown): string {
    return error instanceof Error ? error.message : String(error)
}

/** 型号与硬件版本经常是同一个值（例如都是 LX06），重复只显示一次。 */
function metaText(speaker: XiaomiSpeaker): string {
    const parts: string[] = []
    for (const value of [speaker.model, speaker.hardware]) {
        if (value && !parts.includes(value)) parts.push(value)
    }
    parts.push(speaker.online ? '在线' : '离线')
    return parts.join(' · ')
}
</script>

<style scoped>
.speaker-center :deep(.n-card__content) {
    padding: 4px 26px 0;
}

.sc-head {
    display: flex;
    flex-direction: column;
    gap: 3px;
}

.sc-title {
    font-size: 17px;
    font-weight: 600;
    color: var(--text);
}

.sc-sub {
    font-size: 12px;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-body {
    display: flex;
    flex-direction: column;
    /* 固定高度：两栏内容长短差很多，跟着内容走会在切栏时抖一下。 */
    height: 730px;
    max-height: 80vh;
}

.sc-tabs {
    flex-shrink: 0;
    display: flex;
    gap: 4px;
    padding: 4px;
    margin-bottom: 2px;
    background: var(--bg);
    border-radius: 10px;
}

.sc-tab {
    display: flex;
    gap: 6px;
    align-items: center;
    padding: 8px 15px;
    font-family: inherit;
    font-size: 13px;
    color: var(--text-secondary);
    cursor: pointer;
    background: none;
    border: none;
    border-radius: 8px;
    transition: color var(--transition), background var(--transition), box-shadow var(--transition);
}

.sc-tab:hover {
    color: var(--text);
}

.sc-tab.is-active {
    font-weight: 600;
    color: var(--text);
    background: var(--surface);
    box-shadow: var(--shadow-sm);
}

.sc-tab-hint {
    font-size: 11px;
    font-weight: 400;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-scroll {
    flex: 1;
    min-height: 0;
    /* 左右留白：行内容与分隔线都不贴窗口边缘。 */
    padding: 0 20px 8px;
    overflow-y: auto;
    /* 预留滚动条宽度，避免两栏一个有一个没有导致内容左右横跳。 */
    scrollbar-gutter: stable;
}

.sc-status {
    display: flex;
    gap: 6px;
    align-items: center;
    padding: 14px 0 2px;
    font-size: 12px;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-status .is-warn {
    color: #a5772f;
}

.sc-status-dot {
    width: 6px;
    height: 6px;
    background: #b1463c;
    border-radius: 50%;
}

.sc-status-dot.is-on {
    background: #4d7a58;
}

.sc-status-dot.is-sleep {
    background: #7a6ba8;
}

.sc-empty-action {
    margin-top: 12px;
}

.sc-row {
    display: flex;
    gap: 24px;
    align-items: flex-start;
    justify-content: space-between;
    padding: 18px 0;
    border-bottom: 1px solid var(--border);
}

/* 父行：开关那一行，下面是它的子项，所以不画分隔线。 */
.sc-row.is-parent {
    padding-bottom: 10px;
    border-bottom: none;
}

/* 子行：属于上面那一栏，整体右移 46px 并在左侧留一条竖线。 */
.sc-row.is-child {
    position: relative;
    padding-left: 46px;
}

.sc-row.is-child::before {
    position: absolute;
    top: 20px;
    bottom: 20px;
    left: 20px;
    width: 2px;
    background: var(--border);
    border-radius: 1px;
    content: '';
}

/* 子项的标题略小一点，层级更明确。 */
.sc-row.is-child .sc-row-title {
    font-size: 13.5px;
}

.sc-row-text {
    min-width: 0;
}

.sc-row-title {
    font-size: 14px;
    font-weight: 600;
    color: var(--text);
}

.sc-row-desc {
    margin-top: 5px;
    font-size: 12.5px;
    line-height: 1.75;
    color: var(--text-secondary);
}

.sc-row-desc code {
    padding: 1px 5px;
    font-size: 11.5px;
    background: var(--bg);
    border-radius: 5px;
}

.sc-row-control {
    display: flex;
    flex-shrink: 0;
    gap: 10px;
    align-items: center;
    justify-content: flex-start;
}

/* 开关列：固定宽度，没开关的行留空，保证所有开关落在同一条竖线上。 */
.sc-slot-switch {
    display: flex;
    flex-shrink: 0;
    justify-content: flex-start;
    width: 44px;
}

/* 方框列：步进器/下拉都从这里起，同样固定宽度保证左边界对齐。 */
.sc-slot-box {
    display: flex;
    flex-shrink: 0;
    gap: 6px;
    align-items: center;
    width: 122px;
}

/* 夜间停读那行控件太宽，不套两列。 */
.sc-row-control.is-wide {
    gap: 6px;
}

.sc-qr {
    display: flex;
    gap: 24px;
    align-items: center;
    padding: 20px 0 6px;
}

.sc-qr-box {
    flex-shrink: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    width: 176px;
    height: 176px;
    padding: 10px;
    background: #fff;
    border: 1px solid var(--border);
    border-radius: 12px;
}

.sc-qr-box img {
    width: 100%;
    height: 100%;
    object-fit: contain;
}

.sc-qr-empty {
    font-size: 12px;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-qr-steps {
    flex: 1;
    padding-left: 18px;
    margin: 0;
    font-size: 12.5px;
    line-height: 2;
    color: var(--text-secondary);
}

.sc-qr-steps strong {
    color: var(--text);
}

.sc-qr-meta {
    display: flex;
    gap: 10px;
    align-items: center;
    padding: 8px 0 16px;
    font-size: 12px;
    color: var(--text-secondary);
}

.sc-qr-meta .is-error {
    color: #b1463c;
}

.sc-link {
    padding: 0;
    font-size: 12px;
    color: #a5772f;
    cursor: pointer;
    background: none;
    border: none;
}

.sc-link:disabled {
    cursor: default;
    opacity: 0.6;
}

.sc-speakers {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 14px 0 4px;
}

.sc-speaker {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
    padding: 12px 14px;
    background: var(--bg);
    border-radius: 10px;
}

.sc-speaker-main {
    display: flex;
    gap: 9px;
    align-items: center;
    min-width: 0;
}

.sc-dot {
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    background: #b1463c;
    border-radius: 50%;
}

.sc-dot.is-online {
    background: #4d7a58;
}

.sc-speaker-name {
    overflow: hidden;
    font-size: 13.5px;
    font-weight: 500;
    color: var(--text);
    text-overflow: ellipsis;
    white-space: nowrap;
}

.sc-speaker-meta {
    margin-top: 2px;
    font-size: 11.5px;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-segmented {
    flex-shrink: 0;
    display: flex;
    gap: 2px;
    padding: 3px;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 8px;
}

.sc-segmented button {
    padding: 4px 9px;
    font-size: 11.5px;
    color: var(--text-secondary);
    cursor: pointer;
    background: none;
    border: none;
    border-radius: 6px;
    transition: color var(--transition), background var(--transition);
}

.sc-segmented button:hover {
    color: var(--text);
}

.sc-segmented button.is-active {
    font-weight: 600;
    color: var(--text);
    background: var(--bg);
}

.sc-center {
    display: flex;
    justify-content: center;
    padding: 28px 0;
}

.is-ok {
    color: #4d7a58;
}

.is-bad {
    color: #b1463c;
}

.sc-unit {
    font-size: 12px;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-foot {
    padding: 14px 0 16px;
    margin: 10px 0 0;
    font-size: 12px;
    line-height: 1.75;
    color: var(--text-tertiary, var(--text-secondary));
    border-top: 1px solid var(--border);
}

.sc-actions {
    display: flex;
    justify-content: flex-end;
}

@media (max-width: 720px) {
    .sc-body {
        height: auto;
        min-height: 360px;
        max-height: none;
    }

    .sc-qr {
        flex-direction: column;
        align-items: flex-start;
    }

    .sc-speaker {
        flex-direction: column;
        align-items: stretch;
        gap: 8px;
    }
}
</style>
