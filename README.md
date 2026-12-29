# 🎵 HotDownloader · Docker

> 自建音乐下载站：搜歌、解析分享链接、批量下歌单，接 MCP 给 AI 用，插件还能让家里的小爱音箱「说一句就放」。  
> 基于 [lerdb/HotDownloader](https://github.com/lerdb/HotDownloader) 的 Rust 下载内核与 Vue 3 前端，改造为**单镜像 / 单容器**部署。

![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)

![Rust](https://img.shields.io/badge/rust-1.77.2+-orange.svg)

![Node](https://img.shields.io/badge/node-22.12+-green.svg)

![Docker](https://img.shields.io/badge/docker-24+-2496ED.svg)

**[部署](#-快速部署)** · **[插件](#-插件中心)** · **[汽水音乐](#-汽水音乐)** · **[MCP](#-mcp)** · **[Skill](#-配套-skill)**

---

## 🚀 能做什么

| 能力       | 说明                                      |
| -------- | --------------------------------------- |
| 多平台下载    | QQ 音乐、网易云、酷狗、汽水音乐；并发、断点续传、音质自动降级        |
| 搜索与解析    | 关键词搜歌 / 专辑 / 歌手 / 歌单；分享链接与整段分享文案直接解析成任务 |
| 视频音频解析  | B 站、抖音、快手、小红书、微博、西瓜视频分享链接**只下载音频**；图文内容自动跳过 |
| 批量任务     | 歌单、专辑一键建单，去重、限速、暂停恢复、失败重试               |
| 曲库管理     | 浏览、改名、写标签、删除；下载目录即曲库                    |
| 上传音频     | 拖拽上传本机音频到下载目录，带标签的文件按命名规则自动整理           |
| MCP / 捷径 | 33 个 MCP 工具供 AI 客户端调用；iOS 捷径一条 URL 直接建单 |
| 插件       | 飞牛音乐库自动扫描、小爱音箱语音点歌（详见下节）                |

> 上传支持 mp3 / flac / m4a / aac / wav / ogg / opus 等常见格式与 `.lrc`，单文件上限 512MB；带标题标签的文件按「设置 → 下载 → 文件命名规则」重命名。`.ncm` / `.mgg` / `.mflac` / `.qmc*` / `.kgm` / `.kwm` 等加密容器会被拒绝，需先在客户端解密。

> 视频音频解析参考 [parse-video-py](https://github.com/wujunwei928/parse-video-py) 的平台规则，以 Rust 原生实现。平台直接提供独立音频流时（如 B 站、抖音背景音乐）下载即为纯音频；若只提供带音轨的视频流，下载后由 ffmpeg 提取 `.m4a` 并删除临时视频，可在「设置 → 下载 → FFmpeg 路径」指定 ffmpeg 位置或设置 `HOTDOWNLOADER_FFMPEG` 环境变量（未配置时自动查找 `PATH`）。

> 若某些视频分享页或音频流要求登录态，可在左侧「Cookie 设置」（账号下方）按平台（抖音 / 快手 / 小红书 / 微博 / 西瓜视频）分别填写 Cookie 与自定义请求头（每行 `Name: Value`，支持覆盖 `User-Agent`、`Referer` 等）。每个平台未配置时使用默认请求头预设（常用移动端 UA + 对应站点 Referer）；配置保存在独立凭据文件，解析、链接刷新与音频下载只应用对应平台的配置；界面与 API 只返回各平台配置状态和名称摘要，不回显 Cookie 或请求头的值。

---

## 📸 界面

| 总览                       | 下载任务                       | 搜索                       | 曲库                       |
| ------------------------ | -------------------------- | ------------------------ | ------------------------ |
| <img src="image/总览.png"> | <img src="image/下载任务.png"> | <img src="image/搜索.png"> | <img src="image/曲库.png"> |

| 日志                       | 账号                       | 设置                       | 登录                       |
| ------------------------ | ------------------------ | ------------------------ | ------------------------ |
| <img src="image/日志.png"> | <img src="image/账号.png"> | <img src="image/设置.png"> | <img src="image/登录.png"> |

「温石纸面」浅色主题：暖灰画布 + 纯白卡片 + 近黑主操作，统一圆角、细描边与等宽数字。

---

## 🐳 快速部署

前置：Docker ≥ 24、Docker Compose v2。

```bash
git clone https://github.com/adaier1/hotdownloaderdocker.git
cd hotdownloaderdocker
docker compose up -d --build
```

可选：在仓库根目录新建 `.env` 覆盖默认值（`WEB_PORT`、`AUTH_USERNAME`、`AUTH_PASSWORD`、`DATA_PATH`、`DOWNLOAD_PATH`、`HOTDOWNLOADER_STREAM_BASE`、`QISHUI_SIGNER_*`）。

打开 **http://<主机IP>:8080**，默认账号 **`admin` / `admin123`**。  
登录后到 **设置 → 安全设置** 改密码，结果写入 `/data/auth.json`，重启仍有效。

### compose 关键项

```yaml
services:
  hotdownloader:
    image: ghcr.io/adaier1/hotdownloaderdocker:latest
    ports:
      - "8080:8787"
    environment:
      HOTDOWNLOADER_BIND: "0.0.0.0:8787"   # 容器内监听地址，固定 8787
      HOTDOWNLOADER_DATA_DIR: "/data"
      HOTDOWNLOADER_DOWNLOAD_DIR: "/downloads"
      # 小米音箱拉流地址 = 宿主机局域网 IP + ports 左侧端口
      HOTDOWNLOADER_STREAM_BASE: "http://192.168.31.198:8080"
      AUTH_USERNAME: "admin"
      AUTH_PASSWORD: "admin123"
      TZ: "Asia/Shanghai"
    volumes:
      - ./data:/data
      - ./downloads:/downloads
```

也可以把推流地址写进同目录的 `.env`，compose 中保持透传（仓库自带写法）：

```dotenv
WEB_PORT=8080
HOTDOWNLOADER_STREAM_BASE=http://192.168.31.198:8080
```

```yaml
environment:
  HOTDOWNLOADER_STREAM_BASE: ${HOTDOWNLOADER_STREAM_BASE:-}
```

### 环境变量

| 变量                                          | 默认值                  | 说明                        |
| ------------------------------------------- | -------------------- | ------------------------- |
| `HOTDOWNLOADER_BIND`                        | `0.0.0.0:8787`       | 容器内监听地址                   |
| `HOTDOWNLOADER_DATA_DIR`                    | `/data`              | 数据目录（任务 / 设置 / 凭据）        |
| `HOTDOWNLOADER_WEB_DIR`                     | `/app/dist`          | Web 静态资源                  |
| `HOTDOWNLOADER_DOWNLOAD_DIR`                | `/data/downloads`    | 音乐下载目录                    |
| `AUTH_USERNAME` / `AUTH_PASSWORD`           | `admin` / `admin123` | 初始账号，仅 `auth.json` 不存在时生效 |
| `HOTDOWNLOADER_TOKEN`                       | 空                    | 令牌认证（≥16 字符，与密码二选一）       |
| `HOTDOWNLOADER_STREAM_BASE`                 | 空（自动识别）              | 小米音箱拉流地址，格式 `http://<宿主机局域网IP>:<对外端口>`，端口取 `ports` 左侧映射端口（不是容器内 `8787`）。可写在 compose `environment`，也可写在 `.env`；不跟随浏览器 / FRP 访问地址，容器 / 群晖 / 自定义端口建议显式配置（见下节） |
| `QISHUI_SIGNER_URL` / `QISHUI_SIGNER_TOKEN` | 空                    | 汽水宿主机签名服务（见下节）            |
| `RUST_LOG`                                  | `info`               | 日志级别                      |

### 小米音箱推流地址（`HOTDOWNLOADER_STREAM_BASE`）

服务端生成小爱音箱拉流地址时优先使用 `HOTDOWNLOADER_STREAM_BASE`；不设置时自动识别本机 / 容器网卡 IP + `HOTDOWNLOADER_BIND` 端口。容器 bridge 网络下自动识别到的是**容器 IP + 8787**，局域网里的小爱音箱访问不到，因此 Docker、群晖、自定义端口部署必须显式配置。

**写法一：直接写在 compose 的 `environment`（适合群晖 / NAS 面板里的 compose 编辑框）**

```yaml
services:
  hotdownloader:
    image: ghcr.io/adaier1/hotdownloaderdocker:latest
    ports:
      - "9099:8787"
    environment:
      HOTDOWNLOADER_BIND: "0.0.0.0:8787"
      HOTDOWNLOADER_DATA_DIR: "/data"
      HOTDOWNLOADER_WEB_DIR: "/app/dist"
      HOTDOWNLOADER_DOWNLOAD_DIR: "/downloads"
      HOTDOWNLOADER_STREAM_BASE: "http://192.168.31.132:9099"
```

**写法二：写在同目录 `.env`（仓库自带 compose 通过 `${HOTDOWNLOADER_STREAM_BASE:-}` 透传）**

```dotenv
WEB_PORT=9099
HOTDOWNLOADER_STREAM_BASE=http://192.168.31.132:9099
```

```yaml
ports:
  - "${WEB_PORT:-8080}:8787"
environment:
  HOTDOWNLOADER_STREAM_BASE: ${HOTDOWNLOADER_STREAM_BASE:-}
```

注意事项：

- 地址用**宿主机局域网 IP + `ports` 左侧的对外端口**（与 `WEB_PORT` 保持一致，示例为 `9099`），不要填容器内端口 `8787`。
- `HOTDOWNLOADER_BIND` 固定填 `0.0.0.0:8787`（容器内监听地址）；在 bridge 网络下填宿主机 IP 会导致服务无法监听。
- 不要填 `127.0.0.1`、`localhost`、`host.docker.internal`（音箱无法访问），也不要填 FRP 公网域名，否则音箱取流会绕行 FRP 服务器；确实想走 FRP 时才填公网地址。
- 路径类变量不要带前导空格（如 `" /data"` 会被当成相对路径）。
- 修改后执行 `docker compose up -d` 重建容器生效；小米音响面板「曲库」页底部会显示当前实际推流地址，可用来确认。
- `.env` 只留在部署机本地，不要提交到 git。

### 数据目录

| 路径                                             | 内容                   |
| ---------------------------------------------- | -------------------- |
| `/data/settings.json` `tasks.json` `logs.json` | 设置、任务、运行日志（最近 200 条） |
| `/data/auth.json`                              | 访问密码（界面修改后写入）        |
| `/data/mcp.json` `shortcut.json` `notify.json` | MCP 密钥、捷径密钥、飞书通知     |
| `/data/qq-credentials.json`                    | QQ 音乐登录凭据            |
| `/data/plugins.json`                           | 插件配置（飞牛、音箱模式、轮询参数）   |
| `/data/private/xiaomi.json`                    | 小米账号凭据（`0600`，仅本机）   |
| `/data/library.db`                             | 曲库索引与缺歌记录（SQLite）    |
| `/downloads/`                                  | 下载的音乐文件              |

> 从旧 Web 版（`/api/invoke`）升级：旧 `/data/data.json` 不会自动读取，可把其中的 `settings`、`tasks` 分别存成 `settings.json`、`tasks.json`。

---

## 🧩 插件中心

导航栏「插件」页以卡片排列，点卡片打开配置弹窗，卡片右下角按钮可直接执行该插件的主动作（扫描 / 读音箱）。  
插件彼此独立、各自失败不影响下载主流程，配置统一保存在 `/data/plugins.json`。

### 🐮 飞牛音乐库

下载、上传、删除或修改歌名/歌手后，自动触发飞牛音乐（fnOS `trim.music`）的曲库扫描，新歌立刻出现在飞牛音乐里。曲库页每行的「改名」可分别填写歌名与歌手，其余后缀保持不变并同步内嵌歌名/歌手标签，保存成功后同样按插件的触发策略扫描。

| 配置项     | 说明                                                       |
| ------- | -------------------------------------------------------- |
| NAS 地址  | 填 `http://IP:端口` 即可，自动补全 `/music/api/v1`                 |
| 账号 / 密码 | 密码经 SHA-256 换 `music-token`，不回传前端                        |
| 触发时机    | 完成即扫 / 延迟 N 秒（窗口内多次操作合并成一次）/ 每 N 分钟定时                    |
| 扫描范围    | 增量 `/shared-library/scan` 或全量 `/shared-library/scan-all` |
| 删除时扫描   | 可选，删除音乐后同步移除曲库条目                                         |

### 🔊 小米音响

关联小米账号后读出账号下的小爱音箱，让音箱播放**你飞牛音乐里的曲库**：

> 对音箱说「放一首成都」，几秒内从飞牛音乐曲库出声；说「暂停」「下一首」「停止」立刻响应。曲目检索与音频流都走飞牛音乐（NAS），不再读取本地下载目录。

#### 快速上手

1. **扫码关联**：插件弹窗点「生成二维码」，用绑定了小爱音箱的小米账号扫码确认（约 3 分钟有效）。
2. **读音箱**：登录成功后自动拉取设备列表，卡片上的刷新按钮可手动同步。
3. **登录飞牛音乐**：在面板的「曲库」页填 NAS 地址与飞牛音乐账号密码（与「飞牛音乐库」插件共用配置），登录后可查看曲库曲目。
4. **设置模式**：为每台音箱选择「不接入 / 观察 / 接管」。
5. **先测一次**：在面板里手动点一首歌，确认能出声、音量能回到原值，再开启语音接管。

> 音箱推流地址由服务端确定：优先 `HOTDOWNLOADER_STREAM_BASE`（Docker / 自定义端口 / 多网卡建议填 `http://<宿主机局域网IP>:<对外端口>`），否则自动识别本机默认网卡 IP + 监听端口；**不会使用浏览器访问地址**，这样开了 FRP 穿透时音箱也是直连局域网取流，不绕行服务器。曲库页底部会显示当前实际推流地址。具体 compose / `.env` 写法见上方「小米音箱推流地址」小节。

#### 三种模式

| 模式  | 行为            | 适用           |
| --- | ------------- | ------------ |
| 不接入 | 只出现在列表里，不读不推  | 默认值          |
| 观察  | 只读音箱状态与对话，不出声 | 先看两天，确认识别准不准 |
| 接管  | 允许推流、打断小爱、改音量 | 正式使用         |

> 一台音箱同一时间只能有一个控制方。接管前请先停掉 xiaomusic 这类同类程序，否则两边会互相打断。

#### 语音点歌怎么走

```
你说「放一首成都」
  ↓ 轮询对话记录，按规则解析意图（歌名 / 歌手 / 随机 / 控制）
飞牛音乐曲库有这首吗？
  ├─ 有   → 接管播放：记音量 → 静音 → 打断 → 推流（本服务代理飞牛音频）→ 回读确认 → 还音量
  └─ 没有 → 不干预，交回小爱自己回答（顺带记入「缺歌清单」）
```

- **只播飞牛音乐曲库，曲库没有就交回小爱**：命中的曲目由本服务带上飞牛登录凭据代理取流并透传 Range；没命中我们什么都不做，让小爱按它自己的方式回答，同时把这句口令记进「缺歌清单」方便事后补齐——不会偷偷去在线源抓歌。
- **歌单点播与播放队列**：在「曲库」页点歌单即可按顺序连播，播完自动切下一首；语音说「播放来点古风歌单」「播放随便来点」也会匹配飞牛歌单。单曲点播同样进入单曲队列，由同一套播放监控负责播完自动停止，上一首 / 下一首按飞牛曲库顺序切换；歌单与单曲的队列控制（面板按钮和语音口令）共用同一套逻辑。
- **只认自己人**：推流走短期令牌 `/api/plugins/xiaomi/stream/<token>`，令牌不出服务端；设备按令牌拉流，地址即凭证、过期即失效。
- **回读确认**：接口返回 200 只代表指令发出去了，要看到「设备取流 + 状态在播」才算成功，不会盲目补发。

#### 轮询与限流

语音没有回调通道，只能轮询对话记录，所以频率可调（默认偏保守）：

| 参数   | 作用                          |
| ---- | --------------------------- |
| 轮询间隔 | 醒着时 1–30 秒读一次，越短越灵敏，也越容易被限流 |
| 闲时放慢 | 安静一段时间后自动降频到 6–30 秒         |
| 限流等待 | 被小米限流时所有音箱一起退避，不逐台重试        |
| 睡眠时段 | 设 `HH:MM` 起止，这段时间完全不发请求     |

#### 安全与边界

- 凭据只写 `/data/private/xiaomi.json`（`0600`），页面仅显示打码后的小米 ID，令牌不出服务端；密码不经过本服务。
- 小米接口非官方，固件或接口变更可能导致失效；失败只降级为「小爱自己答」，不崩服务。
- 目前**只支持扫码登录**，账号密码登录未开放；DLNA / Chromecast 投送不在本期范围。
- 飞牛曲库未命中时不会自动下载，也不会去在线源取流：直接交回小爱处理，只留一条缺歌记录（后续可加「自动补下」开关）。

> 本插件的流令牌取流、接管时序与语音口令状态机参考了 [madrays/trackferry](https://github.com/madrays/trackferry)（MIT）的协议实现与实测经验；界面、图标与文案均为本项目自行实现，署名见 `NOTICE`。

---

## 🏗️ 架构

Rust 服务同时托管 Web 页面与 API，浏览器只访问一个端口，无需 nginx，也无需分别部署 web / server。

```
浏览器 ──HTTP──► HotDownloader（单容器 :8787）
                  │
                  ├── /                dist 静态资源
                  ├── /api/music/*     搜索 / 歌单 / 专辑 / 歌手 / 歌词
                  ├── /api/tasks*      任务增删改查与重试
                  ├── /api/plugins*    插件配置与音箱取流
                  ├── /api/login/*     扫码 / 手动登录
                  ├── /api/qishui/*    汽水 Cookie 与签名器
                  ├── /mcp             MCP Streamable HTTP
                  ├── /api/events      SSE 任务 / 设置推送
                  ├── /healthz         健康检查
                  │
                  └── hotdownloader-core
                        · 下载引擎（并发 / 续传 / 降级）
                        · 各平台实现与加密库

                  /data（配置与凭据）  /downloads（音乐文件）
```

- **后端**：`hotdownloader-core`（共享内核）+ `hotdownloader-server`（HTTP / SSE / MCP），与上游 v2.0.0 对齐。
- **前端**：Vue 3 + Naive UI，解析、下载、账号、连接事件统一写入独立日志页。
- **访问认证**：对外监听时必须设置用户名密码或令牌。

---

## 🎧 汽水音乐

只解析分享链接**不需要任何额外依赖**；要会员整曲或搜索，才需要签名。

三条容易误解的事实：

1. **没有网页版**：`www.qishui.com` 只是下载落地页，Cookie 只能从桌面客户端读。
2. **Cookie 不等于能用**：搜索、`hi_res` / `spatial` 档位、会员整曲还要 `x-helios` / `x-medusa` 签名，而签名只能由客户端里的 `bdms.node`（Windows 原生插件）生成。
3. **签名不改变权限**：会员曲 60 秒试听是账号问题，不是签名问题。

缺签名时服务端返回 **`HTTP 200` + 空 body**，表现为「搜不到」「音质不可用」。

### 三种部署形态

| 形态                  | 签名来源                       | 适用              |
| ------------------- | -------------------------- | --------------- |
| A. 服务直接跑 Windows    | 进程内调本机 `bdms.node`         | 单机自用，最省事        |
| B. Docker + 宿主机签名服务 | 容器经 `QISHUI_SIGNER_URL` 调用 | 家用服务器，要完整搜索与高音质 |
| C. 公网 Docker + 本机解析 | 服务端**不需要**签名               | 公网部署，服务端零凭据     |

**形态 B**：在装有汽水客户端的 Windows 上常驻签名服务：

```bash
QISHUI_SIGNER_TOKEN=<token> node scripts/qishui-signer-server.mjs   # 监听 0.0.0.0:8899
```

```env
QISHUI_SIGNER_URL=http://host.docker.internal:8899/sign
QISHUI_SIGNER_TOKEN=<同一个 token>
```

- 终端关掉只会**静默退化**（搜不到、档位变少），不会报错；
- 公网需换隧道地址（Tailscale / Cloudflare Tunnel），且必须 HTTPS 或私有网络——签名请求带 Cookie；
- 自查：`GET /api/qishui/signer` 返回 `{"available":true,"mode":"remote"}` 即正常。

**形态 C**：在能签名的机器上一次性解析出直链，随任务投给服务器：

```bash
python scripts/qishui_stream.py <track_id>
# {"url":"https://…","playAuth":"…","filename":"320.m4a","size":8414936}
```

把这段 JSON 作为 `create_download_task` 的 `stream` 参数或 `POST /api/tasks` 的 `stream` 字段即可，服务器只负责下载与解密。直链带 `expire`，过期需重新解析。

### 常见问题

| 现象                  | 结论                                                               |
| ------------------- | ---------------------------------------------------------------- |
| 解析页只有 320/128/64 三档 | 没有签名（或没装客户端），不是解析失败                                              |
| 搜索汽水返回空             | 已从 Web 搜索页移除；需 agent + 签名，或改用分享链接                                |
| 会员曲目只有 60 秒         | 账号不是会员，签名不影响权限                                                   |
| 昨天能用今天不行            | Cookie 过期（`sid_guard`），重跑 `scripts/qishui_login.py client --mcp` |

> 完整流程（客户端路径、签名器探测、自检）见 `skills/hotdownloader/references/qishui.md`。

---

## ⚡ 快捷指令（iOS 捷径 / 脚本）

把分享链接交给手机「分享 → 运行捷径」，服务端解析后直接建任务，不用打开网页逐首确认。  
入口在 **设置 → 快捷指令**，可复制调用地址、重置 Key。

```
http://<主机IP>:8080/api/shortcut/parse?key=<密钥>&url=<URL 编码后的分享链接>
```

| 参数      | 必填 | 说明                                     |
| ------- | -- | -------------------------------------- |
| `key`   | 是  | 密钥，存于 `/data/shortcut.json`，重置后旧地址立即失效 |
| `url`   | 是  | 分享链接或整段文案，需整体 URL 编码                   |
| `limit` | 否  | 单次最多建单数，默认 `20`，范围 `1–100`             |

返回 `{"ok":true,"message":"已创建 12 个下载任务","createdCount":12,"songs":[…],"failed":[]}`，`message` 可直接用于通知。

> 该接口用 `key` 认证、不经过用户名密码，**等同于凭据**，别外传。只接受 `GET`，其它方法返回 `405`。  
> 音质遵循「默认音质」并自动降级；设为「每次询问」时取该曲最高可用音质。  
> 同样支持 B 站、抖音、快手、小红书、微博、西瓜视频的视频分享链接：只创建音频下载任务（独立音频流直下，仅视频流时由 ffmpeg 提取），图文内容返回失败原因；Cookie 与请求头沿用「Cookie 设置」里对应平台的配置。

**搭建**：新建捷径 → 接收分享的 `URL` → 「URL 编码」→ 「获取 URL 内容」（`GET` 上述地址）→ 取字典值 `message` → 显示通知。

---

## 🤖 MCP

服务在同一端口提供 MCP Streamable HTTP 入口，独立于 Web/API，不影响既有功能。

- 端点：`POST /mcp`（JSON-RPC 2.0）
- 配置：**设置 → MCP 接入**，可复制带密钥的完整链接并重置密钥（存 `/data/mcp.json`）
- 认证二选一：URL 带 `?key=<密钥>`，或请求头 `Authorization: Basic base64(用户名:密码)` / `Bearer <TOKEN>`

**33 个工具**按用途分组：

| 分组     | 工具                                                                                                                                                                                                                  |
| ------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 搜索（11） | `search_songs` `search_albums` `search_artists` `search_playlists` `fetch_album_songs` `fetch_artist_songs` `fetch_artist_albums` `fetch_playlist_songs` `fetch_hot_keywords` `fetch_suggestions` `get_lyric_by_id` |
| 解析（1）  | `parse_link`（任意平台分享链接 → 歌曲或歌单，可直接建单）                                                                                                                                                                                |
| 任务（7）  | `list_tasks` `create_download_task`（支持 `stream` 直链投递）`pause_task` `resume_task` `retry_task` `remove_task` `remove_tasks`                                                                                           |
| 设置（4）  | `get_settings` `patch_settings` `get_default_download_dir` `get_login_status`                                                                                                                                       |
| 曲库（4）  | `list_library` `delete_library_files` `rename_library_file` `write_library_metadata`                                                                                                                                |
| 账号（6）  | `list_accounts` `start_qr_login` `check_qr_login` `save_cookie` `login_with_credentials` `logout_account`                                                                                                           |

**扫码登录**：`start_qr_login` 直接返回二维码图片，可原样转发到聊天窗口；用户扫码后每 2 秒 `check_qr_login`，状态 `waiting → scanned → confirmed`，`done: true` 时凭据已落库。二维码有效期约 3 分钟（酷狗 5 分钟）。

**客户端配置**（推荐用设置页生成的带密钥链接）：

```json
{
  "mcpServers": {
    "hotdownloader": {
      "type": "http",
      "url": "http://<主机IP>:8080/mcp?key=<设置页中的密钥>"
    }
  }
}
```

---

## 📦 配套 Skill

仓库带一份 agent 使用手册 `skills/hotdownloader/`：不是插件、不改运行逻辑，而是把「判断意图 → 匹配资源 → 选音质 → 批量下 → 排错」固化成 Agent Skill，让 Claude / Codex / WorkBuddy 不用每次重新摸索。

```
skills/hotdownloader/
├── SKILL.md          入口：意图路由 + 通道决策 + 硬规则
├── INSTALL.md        安装说明（agent 可照着执行）
└── references/       14 篇细节，按需加载（MCP 工具、HTTP 路由、
                      搜索、选音质、批处理、曲库、账号、汽水、排错…）
```


**让 agent 自己装**（最省事）：把下面这句发给你的 agent：

```
请按这个说明，为我安装 hotdownloader Skill：
https://raw.githubusercontent.com/adaier1/hotdownloaderdocker/main/skills/hotdownloader/INSTALL.md
```

**手动安装**：

```bash
cp -r skills/hotdownloader ~/.workbuddy/skills/          # 用户级
# 或项目级：mkdir -p .workbuddy/skills && cp -r skills/hotdownloader .workbuddy/skills/
```

装好后说一句「用 hotdownloader 技能帮我把这条网易云链接下到服务端」即可。
触发词：下载歌曲、搜歌、下歌单、批量下载、最高音质、无损、任务重试、曲库整理、汽水音乐。

文档与源码一致性可自检（会从 `mcp.rs` / `http.rs` 提取真实接口逐条比对）：

```bash
python skills/hotdownloader/tests/validate_skill.py
# [OK] skill 文档与源码一致
```

---

## 🛠️ 本地开发

```bash
# 1) 后端（默认 127.0.0.1:8787）
HOTDOWNLOADER_BIND=0.0.0.0:8787 \
HOTDOWNLOADER_DATA_DIR=/tmp/hd-data \
HOTDOWNLOADER_WEB_DIR=./dist \
cargo run --manifest-path crates/hotdownloader-server/Cargo.toml

# 2) 前端（vite 自动把 /api 代理到后端）
npm install && npm run dev
```

---

## 🔔 通知（飞书机器人）

**设置 → 通知设置** 开启后，任务完成 / 失败会推送到飞书：填自定义机器人的 FSKEY（也可直接粘贴完整 Webhook），点「发送测试」验证。

获取 FSKEY：飞书群 → 设置 → 群机器人 → 添加「自定义机器人」，Webhook 形如
`https://open.feishu.cn/open-apis/bot/v2/hook/<FSKEY>`。

---

## 🔐 安全

- `/data`（Cookie、密钥、任务记录）与 `/downloads` **不要提交到仓库**，`.gitignore` 已排除。
- `/mcp` 相当于管理员凭据（能写 Cookie、建任务）：公网部署建议在反代层只对自己放行，或定期重置密钥。
- 远程签名服务会收到**完整请求头（含 Cookie）**：只在内网运行、必须设 `QISHUI_SIGNER_TOKEN`；更彻底的做法是「本机解析 + 直链投递」。
- 小米凭据仅存本机 `0600` 文件，不进日志与接口响应；怀疑泄露时在米家改密码即可失效。
- 截分享截图前注意遮挡账号信息。

---

## 📄 许可证与致谢

基于 [Apache License 2.0](LICENSE) 开源，第三方组件许可见 `NOTICE` 与 `THIRD_PARTY_LICENSES.txt`。

- 上游内核与前端：[lerdb/HotDownloader](https://github.com/lerdb/HotDownloader)（Apache-2.0）
- 小米音响插件参考：[madrays/trackferry](https://github.com/madrays/trackferry)（MIT）

---

## ⚠️ 免责声明

**HotDownloader 仅用于学习和研究目的。** 用户需自行承担使用本软件所带来的法律责任。
请确保你下载的音乐文件拥有合法的使用权，遵守相关音乐平台的版权规定。本项目开发者不对任何侵权行为负责。
