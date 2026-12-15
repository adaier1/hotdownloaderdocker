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
                <button type="button" class="sc-tab" :class="{ 'is-active': tab === 'library' }"
                    @click="tab = 'library'">
                    曲库
                    <span class="sc-tab-hint">{{ fnSaved ? '已登录' : '未登录' }}</span>
                </button>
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

                <!-- 二、曲库：登录飞牛音乐账号 -->
                <template v-else-if="tab === 'library'">
                    <div class="sc-status">
                        <span class="sc-status-dot" :class="fnSaved ? 'is-on' : 'is-off'" />
                        <span>{{ fnSaved ? '飞牛音乐账号已登录' : '尚未登录飞牛音乐账号' }}</span>
                        <span v-if="fnSaved" class="is-muted">· {{ fnConfig?.username }} @ {{ fnConfig?.baseUrl }}</span>
                    </div>

                    <!-- 当前歌单播放队列 -->
                    <div v-if="queue" class="sc-queue">
                        <div class="sc-queue-head">
                            <div class="sc-queue-info">
                                <div class="sc-queue-title">
                                    {{ queue.playlistName }}
                                    <span class="sc-queue-pos">{{ queue.index + 1 }} / {{ queue.total }}</span>
                                </div>
                                <div class="sc-queue-track">
                                    {{ queueTrack ? [queueTrack.title || '未命名曲目', queueTrack.artist].filter(Boolean).join(' · ') : '—' }}
                                </div>
                            </div>
                            <div class="sc-queue-actions">
                                <n-button quaternary size="small" :loading="fnQueueBusy === 'previous'"
                                    :disabled="!!fnQueueBusy || !account.linked" @click="onQueueControl('previous')">上一首</n-button>
                                <n-button quaternary size="small" :loading="fnQueueBusy === 'next'"
                                    :disabled="!!fnQueueBusy || !account.linked" @click="onQueueControl('next')">下一首</n-button>
                                <n-button quaternary size="small" :loading="fnQueueBusy === 'stop'"
                                    :disabled="!!fnQueueBusy || !account.linked" @click="onQueueControl('stop')">停止</n-button>
                            </div>
                        </div>
                    </div>

                    <div v-if="fnLoading" class="sc-center"><n-spin size="small" /></div>
                    <div v-else-if="fnLoadError" class="sc-empty">
                        <div class="sc-row-title">读取飞牛音乐账号失败</div>
                        <div class="sc-row-desc">{{ fnLoadError }}</div>
                        <div class="sc-empty-action">
                            <n-button size="small" @click="loadFnConfig">重试</n-button>
                        </div>
                    </div>

                    <template v-else-if="fnConfig">
                        <!-- 已登录：账号摘要 -->
                        <template v-if="fnSaved && !fnEditing">
                            <div class="sc-row">
                                <div class="sc-row-text">
                                    <div class="sc-row-title">飞牛音乐账号</div>
                                    <div class="sc-row-desc">
                                        已登录 <strong>{{ fnConfig.username }}</strong>，与「飞牛音乐库」插件共用这一份账号配置。
                                        <template v-if="fnTestMessage">
                                            <br />
                                            <span :class="fnTestOk ? 'is-ok' : 'is-bad'">
                                                {{ fnTestOk ? '✓' : '×' }} {{ fnTestMessage }}
                                            </span>
                                        </template>
                                    </div>
                                </div>
                                <div class="sc-row-control">
                                    <n-button quaternary size="small" :loading="fnTesting" @click="testFnLogin">测试连接</n-button>
                                    <n-button quaternary size="small" @click="startFnEdit">修改账号</n-button>
                                </div>
                            </div>
                        </template>

                        <!-- 未登录或修改中：登录表单 -->
                        <template v-else>
                            <div class="sc-row sc-row-head">
                                <div class="sc-row-text">
                                    <div class="sc-row-title">{{ fnSaved ? '修改飞牛音乐账号' : '登录飞牛音乐账号' }}</div>
                                    <div class="sc-row-desc">
                                        用飞牛 NAS 上飞牛音乐（trim.music）的账号密码登录。凭据保存在本机，直接复用「飞牛音乐库」插件的配置，密码不会回传页面。
                                    </div>
                                </div>
                            </div>
                            <div class="sc-login-card">
                                <div class="sc-field">
                                    <span class="sc-field-label">NAS 地址</span>
                                    <n-input v-model:value="fnForm.baseUrl" placeholder="http://192.168.1.10:5666" clearable />
                                </div>
                                <div class="sc-field-row">
                                    <div class="sc-field">
                                        <span class="sc-field-label">飞牛音乐账号</span>
                                        <n-input v-model:value="fnForm.username" placeholder="飞牛音乐账号" clearable />
                                    </div>
                                    <div class="sc-field">
                                        <span class="sc-field-label">密码</span>
                                        <n-input v-model:value="fnForm.password" type="password" show-password-on="click"
                                            :placeholder="fnConfig.hasPassword ? '已保存，留空不修改' : '飞牛音乐密码'" clearable />
                                    </div>
                                </div>
                                <div class="sc-login-actions">
                                    <span v-if="fnError" class="is-error">{{ fnError }}</span>
                                    <n-button v-if="fnSaved" size="small" :disabled="fnConnecting" @click="cancelFnEdit">取消</n-button>
                                    <n-button type="primary" :loading="fnConnecting" @click="loginFnMusic">
                                        {{ fnSaved ? '保存修改' : '登录并保存' }}
                                    </n-button>
                                </div>
                            </div>
                        </template>

                        <!-- 飞牛歌单：点播建立播放队列 -->
                        <div class="sc-row sc-row-head">
                            <div class="sc-row-text">
                                <div class="sc-row-title">飞牛歌单</div>
                                <div class="sc-row-desc">
                                    点一个歌单，小米音响会按顺序连播并自动切下一首；语音说「播放 XX 歌单」也能点。
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <n-button size="small" :loading="fnPlaylistsLoading" :disabled="!fnSaved"
                                    @click="loadFnPlaylists(true)">刷新歌单</n-button>
                            </div>
                        </div>

                        <div v-if="!fnSaved" class="sc-empty sc-list-empty">
                            <div class="sc-row-desc">登录飞牛音乐账号后，这里会列出你的飞牛歌单。</div>
                        </div>
                        <div v-else-if="fnPlaylistsLoading && !fnPlaylists.length" class="sc-center">
                            <n-spin size="small" />
                        </div>
                        <div v-else-if="fnPlaylists.length" class="sc-playlists">
                            <div v-for="playlist in fnPlaylists" :key="playlist.guid" class="sc-playlist"
                                :class="{ 'is-playing': queue?.playlistGuid === playlist.guid }">
                                <div class="sc-playlist-main">
                                    <div class="sc-playlist-name">{{ playlist.name || '未命名歌单' }}</div>
                                    <div class="sc-playlist-count">{{ playlist.trackCount }} 首</div>
                                </div>
                                <n-button size="small" :loading="fnPlayingGuid === playlist.guid"
                                    :disabled="!!fnPlayingGuid"
                                    @click="onPlayPlaylist(playlist)">
                                    {{ queue?.playlistGuid === playlist.guid ? '重播' : '播放' }}
                                </n-button>
                            </div>
                        </div>
                        <div v-else class="sc-empty sc-list-empty">
                            <div class="sc-row-desc">{{ fnPlaylistsError || '还没有歌单。' }}</div>
                        </div>

                        <!-- 飞牛曲库曲目 -->
                        <div class="sc-row sc-row-head">
                            <div class="sc-row-text">
                                <div class="sc-row-title">飞牛曲库曲目</div>
                                <div class="sc-row-desc">
                                    小米音响点歌会直接从这里检索并播放，音频由本服务从飞牛音乐代理取流。
                                    <template v-if="fnSaved">
                                        当前{{ fnQuery.trim() ? `匹配 ${fnTracksTotal} 首` : `共 ${fnTracksTotal} 首` }}<template
                                            v-if="fnTracks.length < fnTracksTotal">，显示前 {{ fnTracks.length }} 首</template>。
                                    </template>
                                </div>
                            </div>
                            <div class="sc-row-control">
                                <n-input v-model:value="fnQuery" size="small" placeholder="筛选歌名或歌手" clearable
                                    style="width: 142px" @update:value="onFnQueryChange" />
                                <n-button size="small" :loading="fnTracksLoading" :disabled="!fnSaved"
                                    @click="loadFnTracks(true)">刷新</n-button>
                            </div>
                        </div>

                        <div v-if="!fnSaved" class="sc-empty sc-list-empty">
                            <div class="sc-row-desc">登录飞牛音乐账号后，这里会列出飞牛曲库里的曲目。</div>
                        </div>
                        <div v-else-if="fnTracksLoading && !fnTracks.length" class="sc-center">
                            <n-spin size="small" />
                        </div>
                        <div v-else-if="fnTracks.length" class="sc-tracks">
                            <div v-for="track in fnTracks" :key="track.guid" class="sc-track">
                                <div class="sc-track-main">
                                    <div class="sc-track-title">{{ track.title || '未命名曲目' }}</div>
                                    <div class="sc-track-meta">
                                        {{ [track.artist, track.album].filter(Boolean).join(' · ') || '未知歌手' }}
                                    </div>
                                </div>
                                <span v-if="track.format" class="sc-track-format">
                                    {{ track.format.toUpperCase() }}
                                </span>
                            </div>
                        </div>
                        <div v-else class="sc-empty sc-list-empty">
                            <div class="sc-row-desc">
                                {{ fnTracksError || (fnQuery.trim() ? '没有匹配的曲目。' : '飞牛曲库里还没有曲目。') }}
                            </div>
                        </div>

                        <p class="sc-foot">
                            这里登录的账号与插件中心的「飞牛音乐库」共用配置；修改账号会同步影响该插件的自动扫描触发。<br />
                            音箱推流地址由服务端确定（不跟随浏览器 / FRP 地址）：
                            <code>{{ state?.streamBase || '未识别，请配置 HOTDOWNLOADER_STREAM_BASE' }}</code>
                        </p>
                    </template>
                </template>

                <!-- 三、语音识别设置 -->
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
                                    从飞牛音乐曲库挑一首推给音箱，验证接管链路是否通。留空则随机取一首。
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

                <!-- 四、流程 -->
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
    fetchPlugins,
    saveFnMusic,
    testFnMusic,
    type FnMusicConfig,
    type FnMusicPayload,
} from '../../api/plugins'
import {
    cancelXiaomiQr,
    controlQueue,
    fetchListening,
    fetchXiaomi,
    fetchXiaomiPlaylists,
    fetchXiaomiQr,
    fetchXiaomiQueue,
    fetchXiaomiTracks,
    playPlaylist,
    playSong,
    readHeardNow,
    saveListening,
    setSpeakerMode,
    startXiaomiQr,
    syncXiaomi,
    unlinkXiaomi,
    type FnPlaylistInfo,
    type HeardRecord,
    type ListeningSettings,
    type PlayReport,
    type FnTrackInfo,
    type ListeningView,
    type QueueAction,
    type QueueState,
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
/** 顶部导航：账号设置 / 曲库 / 语音识别设置 / 流程。 */
type PanelTab = 'account' | 'library' | 'voice' | 'flow'
const tab = ref<PanelTab>('account')
const state = ref<XiaomiState | null>(null)
const qr = ref<XiaomiQr | null>(null)
const qrError = ref('')
const now = ref(Date.now())
const listening = ref<ListeningView | null>(null)

/** 曲库页的飞牛音乐账号：直接读写「飞牛音乐库」插件配置，两处共用同一份凭据。 */
const fnConfig = ref<FnMusicConfig | null>(null)
const fnLoading = ref(false)
const fnLoadError = ref('')
const fnForm = reactive({ baseUrl: '', username: '', password: '' })
const fnError = ref('')
const fnEditing = ref(false)
const fnConnecting = ref(false)
const fnTesting = ref(false)
const fnTestOk = ref(false)
const fnTestMessage = ref('')
const fnTracks = ref<FnTrackInfo[]>([])
const fnTracksTotal = ref(0)
const fnTracksLoading = ref(false)
const fnTracksLoaded = ref(false)
const fnTracksError = ref('')
const fnQuery = ref('')
let fnSearchTimer: number | undefined
const fnPlaylists = ref<FnPlaylistInfo[]>([])
const fnPlaylistsLoading = ref(false)
const fnPlaylistsLoaded = ref(false)
const fnPlaylistsError = ref('')
const fnPlayingGuid = ref('')
const fnQueueBusy = ref<QueueAction | ''>('')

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
/** 已保存飞牛音乐地址、账号和密码，视为已登录。 */
const fnSaved = computed(() => {
    const config = fnConfig.value
    return Boolean(
        config && config.baseUrl.trim() && config.username.trim() && config.hasPassword,
    )
})
const queue = computed<QueueState | null>(() => state.value?.queue ?? null)
const queueTrack = computed(() => {
    const current = queue.value
    if (!current || current.tracks.length === 0) return null
    return current.tracks[current.index] ?? current.tracks[0] ?? null
})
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
        void loadFnConfig()
        await loadState()
        if (account.value.linked) {
            // 打开就顺手刷一次音箱在线状态，不弹提示。
            await resync(true)
            await loadListening()
            startListening()
        }
    },
)

// 切到曲库页时才拉账号、歌单与曲目，打开面板本身不发额外请求。
watch(tab, (value) => {
    if (value !== 'library') return
    void refreshQueue()
    if (!fnConfig.value) {
        if (!fnLoading.value) void loadFnConfig()
        return
    }
    if (!fnSaved.value) return
    if (!fnTracksLoaded.value && !fnTracksLoading.value) void loadFnTracks(false)
    if (!fnPlaylistsLoaded.value && !fnPlaylistsLoading.value) void loadFnPlaylists(false)
})

onUnmounted(() => {
    stopTicking()
    stopListening()
    if (saveTimer) clearTimeout(saveTimer)
    if (fnSearchTimer) clearTimeout(fnSearchTimer)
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
        void refreshQueue()
    }, 3000)
}

/** 面板打开时轻量同步队列，语音切歌后按钮与进度也能跟上。 */
async function refreshQueue() {
    try {
        const next = await fetchXiaomiQueue()
        if (state.value) state.value.queue = next
    } catch {
        // 队列只是辅助状态，拉不到不打扰用户。
    }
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

function applyFnConfig(config: FnMusicConfig) {
    fnConfig.value = config
    fnForm.baseUrl = config.baseUrl
    fnForm.username = config.username
    fnForm.password = ''
}

async function loadFnConfig() {
    fnLoading.value = true
    fnLoadError.value = ''
    try {
        const list = await fetchPlugins()
        const plugin = list.find((item) => item.id === 'fnmusic')
        if (!plugin) throw new Error('插件列表里没有「飞牛音乐库」')
        applyFnConfig(plugin.config as FnMusicConfig)
        fnEditing.value = false
        fnQuery.value = ''
        fnTracks.value = []
        fnTracksTotal.value = 0
        fnTracksLoaded.value = false
        fnTracksError.value = ''
        fnPlaylists.value = []
        fnPlaylistsLoaded.value = false
        fnPlaylistsError.value = ''
        void loadFnTracks(false)
        void loadFnPlaylists(false)
    } catch (error) {
        fnLoadError.value = errorText(error)
    } finally {
        fnLoading.value = false
    }
}

/** 沿用飞牛插件的其它字段，只替换登录相关的地址与凭据。 */
function fnPayload(): FnMusicPayload | null {
    const config = fnConfig.value
    if (!config) return null
    return {
        enabled: config.enabled,
        baseUrl: fnForm.baseUrl.trim(),
        username: fnForm.username.trim(),
        password: fnForm.password,
        scanMode: config.scanMode,
        delaySeconds: config.delaySeconds,
        scheduleEnabled: config.scheduleEnabled,
        intervalMinutes: config.intervalMinutes,
        scheduleLibraryGuids: [...config.scheduleLibraryGuids],
        scanAll: config.scanAll,
        libraryGuid: config.libraryGuid,
        scanOnDelete: config.scanOnDelete,
    }
}

async function loginFnMusic() {
    const payload = fnPayload()
    if (!payload || !fnConfig.value) return
    fnError.value = ''
    fnTestMessage.value = ''
    if (!payload.baseUrl) {
        fnError.value = '请填写 NAS 地址'
        return
    }
    if (!payload.username) {
        fnError.value = '请填写飞牛音乐账号'
        return
    }
    if (!payload.password && !fnConfig.value.hasPassword) {
        fnError.value = '请填写飞牛音乐密码'
        return
    }
    fnConnecting.value = true
    try {
        const tested = await testFnMusic(payload)
        if (!tested.ok) {
            fnError.value = tested.message || '登录失败'
            message.error(fnError.value)
            return
        }
        const list = await saveFnMusic(payload)
        const current = list.find((item) => item.id === 'fnmusic')
        if (current) applyFnConfig(current.config as FnMusicConfig)
        fnEditing.value = false
        fnQuery.value = ''
        fnTracks.value = []
        fnTracksTotal.value = 0
        fnTracksLoaded.value = false
        fnPlaylists.value = []
        fnPlaylistsLoaded.value = false
        fnPlaylistsError.value = ''
        message.success(`飞牛音乐账号已登录：${payload.username}`)
        emit('changed')
        await Promise.all([loadFnTracks(false), loadFnPlaylists(false)])
    } catch (error) {
        fnError.value = errorText(error)
        message.error(fnError.value)
    } finally {
        fnConnecting.value = false
    }
}

async function testFnLogin() {
    fnTesting.value = true
    fnTestOk.value = false
    fnTestMessage.value = ''
    try {
        const result = await testFnMusic()
        fnTestOk.value = result.ok
        fnTestMessage.value = result.message
        if (result.ok) message.success(result.message || '连接成功')
        else message.error(result.message || '连接失败')
    } catch (error) {
        fnTestOk.value = false
        fnTestMessage.value = errorText(error)
        message.error(fnTestMessage.value)
    } finally {
        fnTesting.value = false
    }
}

function startFnEdit() {
    if (!fnConfig.value) return
    applyFnConfig(fnConfig.value)
    fnError.value = ''
    fnEditing.value = true
}

function cancelFnEdit() {
    if (fnConfig.value) applyFnConfig(fnConfig.value)
    fnError.value = ''
    fnEditing.value = false
}

let fnTracksRequest = 0

async function loadFnTracks(notify = false) {
    const requestId = ++fnTracksRequest
    if (!fnSaved.value) {
        fnTracks.value = []
        fnTracksTotal.value = 0
        fnTracksLoaded.value = false
        fnTracksLoading.value = false
        fnTracksError.value = ''
        return
    }
    fnTracksLoading.value = true
    fnTracksError.value = ''
    try {
        const result = await fetchXiaomiTracks(fnQuery.value)
        if (requestId !== fnTracksRequest) return
        fnTracksLoaded.value = true
        if (result.ok) {
            fnTracks.value = result.tracks
            fnTracksTotal.value = result.total
        } else {
            fnTracks.value = []
            fnTracksTotal.value = 0
            fnTracksError.value = result.message || '读取飞牛曲库失败'
            if (notify) message.error(fnTracksError.value)
        }
    } catch (error) {
        if (requestId !== fnTracksRequest) return
        fnTracks.value = []
        fnTracksTotal.value = 0
        fnTracksError.value = errorText(error)
        if (notify) message.error(fnTracksError.value)
    } finally {
        if (requestId === fnTracksRequest) fnTracksLoading.value = false
    }
}

/** 输入筛选词后稍等片刻再查，避免每敲一个字就请求一次。 */
function onFnQueryChange(_value: string) {
    if (fnSearchTimer) clearTimeout(fnSearchTimer)
    fnSearchTimer = window.setTimeout(() => {
        fnSearchTimer = undefined
        void loadFnTracks(false)
    }, 350)
}

let fnPlaylistsRequest = 0

async function loadFnPlaylists(notify = false) {
    const requestId = ++fnPlaylistsRequest
    if (!fnSaved.value) {
        fnPlaylists.value = []
        fnPlaylistsLoaded.value = false
        fnPlaylistsLoading.value = false
        fnPlaylistsError.value = ''
        return
    }
    fnPlaylistsLoading.value = true
    fnPlaylistsError.value = ''
    try {
        const result = await fetchXiaomiPlaylists()
        if (requestId !== fnPlaylistsRequest) return
        fnPlaylistsLoaded.value = true
        if (result.ok) {
            fnPlaylists.value = result.playlists
            if (result.playlists.length === 0) fnPlaylistsError.value = '账号下还没有歌单。'
        } else {
            fnPlaylists.value = []
            fnPlaylistsError.value = result.message || '读取飞牛歌单失败'
            if (notify) message.error(fnPlaylistsError.value)
        }
    } catch (error) {
        if (requestId !== fnPlaylistsRequest) return
        fnPlaylists.value = []
        fnPlaylistsError.value = errorText(error)
        if (notify) message.error(fnPlaylistsError.value)
    } finally {
        if (requestId === fnPlaylistsRequest) fnPlaylistsLoading.value = false
    }
}

async function onPlayPlaylist(playlist: FnPlaylistInfo) {
    if (fnPlayingGuid.value) return
    if (!account.value.linked) {
        message.warning('请先在「账号设置」里关联小米账号')
        return
    }
    if (!speakers.value.some((item) => item.mode === 'takeover')) {
        message.warning('请先把一台音箱设为「接管」模式')
        return
    }
    fnPlayingGuid.value = playlist.guid
    try {
        const result = await playPlaylist(playlist.guid)
        if (state.value) state.value.queue = result.queue ?? null
        if (result.ok) message.success(`开始播放歌单：${playlist.name || '未命名歌单'}`)
        else message.error(result.message || '歌单播放失败')
    } catch (error) {
        message.error(errorText(error))
    } finally {
        fnPlayingGuid.value = ''
    }
}

async function onQueueControl(action: QueueAction) {
    if (fnQueueBusy.value) return
    fnQueueBusy.value = action
    try {
        const result = await controlQueue(action)
        if (state.value) state.value.queue = result.queue ?? null
        if (result.ok) {
            message.success(
                action === 'stop' ? '已停止播放' : action === 'next' ? '已切到下一首' : '已切到上一首',
            )
        } else {
            message.error(result.message || '操作失败')
        }
    } catch (error) {
        message.error(errorText(error))
    } finally {
        fnQueueBusy.value = ''
    }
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

.sc-status .is-muted {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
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

.sc-status-dot.is-off {
    background: #b9b3a8;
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

/* 表单与列表前的标题行：下面紧跟自己的卡片，不需要分隔线。 */
.sc-row.sc-row-head {
    padding-bottom: 8px;
    border-bottom: none;
}

/* 曲库页：飞牛音乐账号登录表单 */
.sc-login-card {
    display: flex;
    flex-direction: column;
    gap: 14px;
    padding: 16px;
    background: var(--bg);
    border-radius: 10px;
}

.sc-field {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
}

.sc-field-row {
    display: flex;
    gap: 12px;
}

.sc-field-label {
    font-size: 12px;
    color: var(--text-secondary);
}

.sc-login-actions {
    display: flex;
    gap: 10px;
    align-items: center;
    justify-content: flex-end;
    padding-top: 2px;
}

.sc-login-actions .is-error {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    line-height: 1.5;
    color: #b1463c;
}

/* 曲库页：当前播放队列 */
.sc-queue {
    padding: 12px 14px;
    margin-top: 12px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 10px;
}

.sc-queue-head {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
}

.sc-queue-info {
    min-width: 0;
}

.sc-queue-title {
    display: flex;
    gap: 8px;
    align-items: baseline;
    font-size: 13.5px;
    font-weight: 600;
    color: var(--text);
}

.sc-queue-pos {
    font-family: var(--mono, monospace);
    font-size: 11px;
    font-weight: 400;
    color: var(--text-tertiary, var(--text-secondary));
}

.sc-queue-track {
    margin-top: 3px;
    overflow: hidden;
    font-size: 12px;
    color: var(--text-secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
}

.sc-queue-actions {
    display: flex;
    flex-shrink: 0;
    gap: 2px;
}

/* 曲库页：飞牛歌单列表 */
.sc-playlists {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 4px 0 12px;
}

.sc-playlist {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 14px;
    background: var(--bg);
    border: 1px solid transparent;
    border-radius: 10px;
}

.sc-playlist.is-playing {
    border-color: var(--accent);
}

.sc-playlist-main {
    min-width: 0;
}

.sc-playlist-name {
    overflow: hidden;
    font-size: 13.5px;
    font-weight: 500;
    color: var(--text);
    text-overflow: ellipsis;
    white-space: nowrap;
}

.sc-playlist-count {
    margin-top: 2px;
    font-size: 11.5px;
    color: var(--text-tertiary, var(--text-secondary));
}

/* 曲库页：飞牛曲目列表 */
.sc-tracks {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding: 4px 0 4px;
}

.sc-track {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 9px 14px;
    background: var(--bg);
    border-radius: 10px;
}

.sc-track-main {
    min-width: 0;
}

.sc-track-title {
    overflow: hidden;
    font-size: 13.5px;
    font-weight: 500;
    color: var(--text);
    text-overflow: ellipsis;
    white-space: nowrap;
}

.sc-track-meta {
    margin-top: 2px;
    overflow: hidden;
    font-size: 11.5px;
    color: var(--text-tertiary, var(--text-secondary));
    text-overflow: ellipsis;
    white-space: nowrap;
}

.sc-track-format {
    flex-shrink: 0;
    padding: 2px 7px;
    font-family: var(--mono, monospace);
    font-size: 10px;
    letter-spacing: 0.04em;
    color: var(--text-tertiary, var(--text-secondary));
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: 5px;
}

.sc-list-empty {
    padding: 4px 0 12px;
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

.sc-foot code {
    padding: 1px 5px;
    font-size: 11px;
    background: var(--bg);
    border-radius: 4px;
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

    .sc-field-row {
        flex-direction: column;
    }
}
</style>
