<template>
    <div class="album-view">
        <n-button @click="goBack">{{ backLabel }}</n-button>
        <div v-if="loading && !loaded" class="loading">
            <n-spin size="medium" description="正在获取专辑歌曲…" />
        </div>
        <n-alert v-else-if="error && !loaded" type="error" title="获取专辑失败">
            {{ error }}
            <n-button @click="loadAlbum">重试</n-button>
        </n-alert>
        <template v-else-if="album">
            <div class="album-header">
                <img v-if="album.coverUrl" :src="album.coverUrl" alt="专辑封面" />
                <div class="album-info">
                    <h2>{{ album.name || '专辑' }}</h2>
                    <p>
                        <ArtistNames :platform="platform" :artists="album.artists" :fallback="album.artist"
                            @click-artist="openRelatedArtist" />
                    </p>
                    <p>{{ album.songCount }} 首<span v-if="album.publishDate"> · {{ album.publishDate }}</span></p>
                </div>
            </div>
            <SearchResultList :songs="songs" v-model:selectedIds="selectedIds" :has-more="hasMore"
                :loading-more="loadingMore" @load-more="loadMore" @download="downloadSingle"
                @click-artist="openRelatedArtist" @click-album="openSongAlbum" @retry="loadAlbum" />
            <n-alert v-if="loadError" type="error" title="加载后续歌曲失败">
                {{ loadError }}
            </n-alert>
            <BatchDownloadBar v-if="selectedIds.length" :selected-count="selectedIds.length" @batch-download="downloadSelected" />
        </template>
    </div>
</template>

<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { useRoute } from 'vue-router'
import { NButton, NSpin, NAlert } from 'naive-ui'
import type { AlbumInfo, SongInfo } from '../types'
import { fetchAlbumSongs } from '../api/musicApi'
import { useDownloadActions } from '../composables/useDownloadActions'
import SearchResultList from '../components/search/SearchResultList.vue'
import BatchDownloadBar from '../components/search/BatchDownloadBar.vue'
import ArtistNames from '../components/search/ArtistNames.vue'
import { useMusicNavigation } from '../composables/useMusicNavigation'

const route = useRoute()
const { openRelatedArtist, openSongAlbum, goBack, backLabel } = useMusicNavigation()
const query = { ...route.query }
const platform = typeof query.platform === 'string' ? query.platform : ''
const album = ref<AlbumInfo | null>(null)
const songs = ref<SongInfo[]>([])
const selectedIds = ref<string[]>([])
const loading = ref(false)
const loaded = ref(false)
const loadingMore = ref(false)
const hasMore = ref(false)
const error = ref('')
const loadError = ref('')
let page = 0
const {
    downloadSingle,
    batchDownload
} = useDownloadActions()
async function loadAlbum() {
    if (loading.value) return
    album.value = null
    songs.value = []
    selectedIds.value = []
    error.value = ''
    loadError.value = ''
    hasMore.value = false
    loaded.value = false
    page = 0
    loading.value = true
    try {
        if (typeof query.platform !== 'string' || typeof query.id !== 'string') throw new Error('缺少专辑信息，请返回搜索重新选择')
        const result = await fetchAlbumSongs(query.platform, query.id, 1)
        album.value = {
            ...result.album,
            name: result.album.name || (typeof query.name === 'string' ? query.name : ''),
            artist: result.album.artist || (typeof query.artist === 'string' ? query.artist : ''),
            publishDate: result.album.publishDate || (typeof query.date === 'string' ? query.date : ''),
        }
        songs.value = result.songs
        hasMore.value = result.has_more ?? false
        page = 1
        loaded.value = true
    } catch (e) {
        error.value = String(e)
    } finally {
        loading.value = false
    }
}

async function loadMore() {
    if (loadingMore.value || !hasMore.value || typeof query.platform !== 'string' || typeof query.id !== 'string') return
    loadingMore.value = true
    loadError.value = ''
    try {
        const result = await fetchAlbumSongs(query.platform, query.id, page + 1)
        const ids = new Set(songs.value.map(song => song.mid))
        songs.value = [...songs.value, ...result.songs.filter(song => {
            if (ids.has(song.mid)) return false
            ids.add(song.mid)
            return true
        })]
        hasMore.value = result.has_more ?? false
        page++
    } catch (e) {
        loadError.value = String(e)
    } finally {
        loadingMore.value = false
    }
}

onMounted(loadAlbum)

function downloadSelected() {
    batchDownload(songs.value.filter(song => selectedIds.value.includes(song.mid)))
}
</script>

<style scoped>
.album-view {
    display: flex;
    flex-direction: column;
    gap: 20px;
    min-width: 0;
}

.album-view > .n-button {
    align-self: flex-start;
}

.loading {
    display: flex;
    justify-content: center;
    padding: 48px 0;
}

.album-header {
    display: flex;
    align-items: center;
    gap: 20px;
}

.album-header img {
    width: 120px;
    height: 120px;
    flex-shrink: 0;
    object-fit: cover;
    border-radius: 10px;
}

.album-info {
    min-width: 0;
    overflow-wrap: anywhere;
}

.album-info h2 {
    margin: 0 0 8px;
}

.album-info p {
    margin: 4px 0;
    color: var(--color-text-secondary);
}

@media (max-width: 480px) {
    .album-header {
        gap: 12px;
    }

    .album-header img {
        width: 80px;
        height: 80px;
    }
}
</style>
