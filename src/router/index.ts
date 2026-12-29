import { createRouter, createWebHashHistory, type RouteRecordRaw } from 'vue-router'

const routes: RouteRecordRaw[] = [
    {
        path: '/',
        redirect: '/dashboard',
    },
    {
        path: '/dashboard',
        name: 'dashboard',
        component: () => import('../views/DashboardView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/search',
        name: 'search',
        component: () => import('../views/SearchView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/artist',
        name: 'artist',
        component: () => import('../views/ArtistView.vue'),
    },
    {
        path: '/album',
        name: 'album',
        component: () => import('../views/AlbumView.vue'),
    },
    {
        path: '/playlist',
        name: 'playlist',
        component: () => import('../views/PlaylistView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/upload',
        name: 'upload',
        component: () => import('../views/UploadView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/task',
        name: 'task',
        component: () => import('../views/TaskView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/library',
        name: 'library',
        component: () => import('../views/LibraryView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/logs',
        name: 'logs',
        component: () => import('../views/LogView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/plugins',
        name: 'plugins',
        component: () => import('../views/PluginsView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/account',
        name: 'account',
        component: () => import('../views/AccountView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/cookie',
        name: 'cookie',
        component: () => import('../views/CookieView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/settings',
        name: 'settings',
        component: () => import('../views/SettingsView.vue'),
        meta: { keepAlive: true },
    },
    {
        path: '/settings/about',
        name: 'about',
        component: () => import('../views/AboutView.vue'),
        meta: { keepAlive: false },
    },
]

const router = createRouter({
    history: createWebHashHistory(),
    routes,
})

export default router
