# SWorkshop Downloader

一个面向 Windows 的 Steam 创意工坊 MOD 浏览器 / 下载 / 管理工具。Tauri 2 + React + Rust 构建，单文件可执行，本地 SQLite 存储，不依赖云端服务。

> 本仓库是 [ZerosSyrex/SWorkshop-Downloader](https://github.com/ZerosSyrex/SWorkshop-Downloader) 的**本地修改版**，包含若干网络层、界面与安全修复。上游版权归原作者所有。

[English](README.en.md)

---

## 功能

### 创意工坊
- 按 AppID / 游戏名检索工坊列表，支持排序（最热门、最新发布、评分最高、订阅最多）、关键词与标签过滤、分页
- 右侧详情面板：封面、多张展示图、文件大小、更新时间、订阅数、标签、完整简介（读取 `GetPublishedFileDetails` 的长描述，而非列表里的一句话）
- 简介支持 BBCode 渲染（栈式容错解析），可一键翻译成中文并缓存到本地
- 列表卡片支持直接下载、收藏；点标题即打开详情
- 依赖（前置 MOD）弹窗：已安装项灰显不可改，未安装项可勾选，确认后只装勾选项
- 简介里的外部链接会被提取成「外部分发」入口，点开即跳转（Nexus / GitHub / 作者站点等）

### 多源发现
- Thunderstore：先选社区、再搜包，支持重建索引、排序、一键安装到指定目录
- GitHub：仓库搜索
- Nexus Mods：需要个人 API Key，支持 latest / updated / trending，游戏域名支持从已加载列表模糊匹配
- ModDB：关键词检索（站点有 Cloudflare 人机校验，服务端 403 时会自动改用浏览器打开搜索结果）
- 统一的右侧详情面板，描述支持自动翻译

### 本地游戏与映射
- Steam 库自动发现（解析 `libraryfolders.vdf`，`appworkshop_*.acf` 与 `appmanifest_*.acf` 双路扫描，未用过工坊的游戏也能列出）
- 破解版 / 免安装版扫描：识别 `steam_appid.txt`、`steam_settings/`、`steam_emu.ini`、`flt.ini`、`tenoke.ini`、`codex.ini`、`rune.ini`、已知可执行文件，并对任意疑似主程序做兜底识别（带安装器/崩溃转储黑名单）
- 扫描到的候选可自动按目录名 / exe 名去商店查 AppID：唯一命中自动填入，多个命中列出候选由你选择，也可直接手填
- 映射表支持「新建配置」、编辑、删除；路径盘符统一大写显示
- 「我的游戏」页：只列出已检索并完成映射的游戏，卡片含游戏封面、已装 MOD 数，可展开查看具体 MOD

### MOD 库与收藏
- MOD 库按游戏分组：先看游戏卡片，再进该游戏的 MOD 列表
- 启用 / 禁用、卸载、检查更新、导出 / 导入 MOD 清单
- 收藏夹按游戏分组（游戏卡片墙 → 点开看该游戏的收藏），来源仅作为标注

### 下载与网络
- 队列支持并发、暂停、取消、重试、清理已完成
- 通用链接下载支持多线程 Range 分片（并发可调），服务器不支持 Range 时自动降级单线程
- 三种线路模式：自动（跟随系统代理）/ 直连（忽略一切代理，适配 Steam++ 这类 hosts 反向代理）/ 手动代理
- 网络自检：并发探测 Steam API、Steam 社区、Thunderstore，按连续成功次数判定「稳定 / 基本可用 / 不可用」，支持自动检测并修复线路
- 下载与查询使用不同超时策略：查询接口有全局超时，文件下载只保留连接超时

### 其它
- 简体中文 / English / Tiếng Việt 三语界面
- 自定义主题色、背景图与透明度
- 数据目录支持三种位置：程序目录、系统 AppData、自定义文件夹（切换时自动迁移）

---

## 技术栈

| 层 | 选型 |
|---|---|
| 桌面框架 | Tauri 2 |
| 前端 | React 18、TypeScript、Vite 6、framer-motion、lucide-react |
| 后端 | Rust（reqwest+rustls、rusqlite、scraper、zip / sevenz-rust2 / tar / flate2） |
| 存储 | SQLite（单文件，位于数据目录） |
| 下载 | SteamCMD（工坊物品）+ 自研多线程 Range 下载器（任意链接 / Thunderstore 包） |

---

## 环境要求

- Windows 10 / 11（x64），需要 WebView2 运行时（Win11 自带）
- Node.js 18+
- Rust（stable）+ MSVC 生成工具 + Windows SDK
- 可选：SteamCMD（应用内可自动下载初始化）

## 开发与构建

```powershell
npm install
npm run tauri dev          # 开发模式
```

正式构建（本机使用的环境变量方式，避免 Git 自带 link.exe 抢占 MSVC 链接器）：

```powershell
$msvc='C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Tools\MSVC\14.44.35207'
$sdk='C:\Program Files (x86)\Windows Kits\10'
$env:RUSTUP_HOME='D:\TOOL\rust\rustup'; $env:CARGO_HOME='D:\TOOL\rust\cargo'
$env:PATH="$msvc\bin\Hostx64\x64;D:\TOOL\rust\cargo\bin;D:\TOOL\Nodejs;$env:PATH"
$env:INCLUDE="$msvc\include;$sdk\Include\10.0.26100.0\ucrt;$sdk\Include\10.0.26100.0\um;$sdk\Include\10.0.26100.0\shared;$sdk\Include\10.0.26100.0\winrt;$sdk\Include\10.0.26100.0\cppwinrt"
$env:LIB="$msvc\lib\x64;$sdk\Lib\10.0.26100.0\ucrt\x64;$sdk\Lib\10.0.26100.0\um\x64"

cd <项目根>
npm.cmd run tauri build -- --no-bundle   # 只产出 exe，不打安装包
# 需要安装包时去掉 --no-bundle；签名环节需要 TAURI_SIGNING_PRIVATE_KEY
```

## 配置

首次运行建议在「设置」中完成：

| 项 | 用途 | 是否必需 |
|---|---|---|
| Steam Web API Key | 工坊列表 / 详情 / 合集解析 | 强烈建议 |
| Nexus API Key | 多源里的 Nexus 列表 | 可选 |
| 线路模式 | 自动 / 直连 / 手动代理 | 按网络环境 |
| 翻译引擎 | 自动（MyMemory → Google 兜底）/ 单引擎 / 关闭 | 可选 |
| Steam 账号 | 下载需拥有该游戏的工坊物品时使用 | 可选（默认匿名） |

获取 API Key 的地址：Steam `https://steamcommunity.com/dev/apikey`，Nexus `https://www.nexusmods.com/users/myaccount?tab=api`。

---

## 已知限制

- **SteamCMD 下载权限**：匿名登录只能下载“对匿名开放”的工坊物品；**需要拥有该游戏的物品必须改用账号登录**，Web API Key 不参与下载授权。失败时界面会明确提示。
- **ModDB**：站点启用 Cloudflare 校验，服务端请求通常返回 403，此时会降级为用系统浏览器打开搜索结果。
- **Nexus 游戏域名**：接口只认网站 URL 中的 slug（如 `stellarblade`、`stardewvalley`），不接受中文名。
- **翻译**：走免费接口（MyMemory / Google 非官方端点），有额度与限流；超长简介分段翻译，结果写入本地缓存，90 天后清理。
- **图标**：本地游戏的封面优先取 Steam CDN，失败时回退游戏目录内的 `*.ico / logo.png / icon.png`，再失败显示首字母。
- 自动识别 AppID 依赖商店搜索，同名/续作/原声带较多时会给出多个候选，需要人工确认。

---

## 目录结构

```
src/                    前端
  components/           通用组件（BBCode、依赖选择、游戏图标、日志抽屉等）
  views/                页面（队列、工坊浏览、多源、MOD 库、我的游戏、收藏夹、游戏与配置、设置）
  lib/                  Tauri IPC 封装、BBCode 解析、主题
  i18n/                 zh / en / vi
src-tauri/
  src/                  Rust 后端（steam_api、steam_lib、scanner、installer、queue、downloader、sources、net 等）
  tauri.conf.json       应用配置
```

## 数据目录

默认位置可在「设置 → 数据位置」切换：

```
<数据目录>/
  sworkshop.db          SQLite 数据库
  logs/app.log          运行日志
  staging/              下载暂存
  steamcmd/             SteamCMD 运行时
```

---

## 免责声明

- 本工具仅用于**管理与下载你有权访问的内容**。工坊物品的下载权限由 Steam 与游戏授权决定，本项目**不提供任何绕过该权限的功能**。
- 使用第三方镜像、借用他人凭证等方式获取受访问控制的内容，可能违反 Steam 订阅协议并带来账号风险，与本项目无关。
- 请自行确认所下载 MOD 的许可条款；重新分发他人作品前需取得作者授权。

## 致谢

- 上游项目：[ZerosSyrex/SWorkshop-Downloader](https://github.com/ZerosSyrex/SWorkshop-Downloader)
- 依赖项目：Tauri、React、Rust 生态及 [Thunderstore](https://thunderstore.io)、[Nexus Mods](https://www.nexusmods.com)、[ModDB](https://www.moddb.com) 等平台的公开接口
