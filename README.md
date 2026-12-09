# 始终音乐（shizhong-music-player）

一款原生桌面音乐播放器。上游是 [Hummingbird 0.4.1](https://github.com/hummingbird-player/hummingbird)（Rust + GPUI 自绘界面，没有 WebView 组件），这里是围绕自己使用习惯改的本地分支：加了一套全屏唱片机播放页，做了中文化与品牌化，并把 Windows 上的窗口行为按自己想要的改掉。

本仓库不是上游官方发行版，改动也未必会合回上游。

![播放页](screenshots/更名-始终音乐.png)

## 这个分支改了什么

### 1. 全屏唱片机播放页

点底部信息区的封面，整个窗口切到播放页，不是浮层叠上去，主界面让位。

- 左半是唱片卡片，右半是歌词，卡片宽高比 `1.42 / 1.12`，窄于 560 逻辑像素自动切成 360×560 的迷你布局。
- 封面占盘面 70%，跟着唱片一起转，10 秒一圈（36°/s）。盘面颜色按封面主色动态算，换歌第一帧就是最终配色。
- 封面旋转预先烘好 150 帧（每帧 2.4°，448×448 位图），播放时只是查表换帧，不占 CPU。代价是换歌那一瞬多烘一轮，工作集多 70~85 MB。
- 唱臂按真实唱机摆位算几何：落针时臂身与盘沿相切，落针 0.85 半径处，抬臂 34°，落下、抬起都是 0.32 秒。
- 盘面反光用两段不等长的弧，转满 360° 才复现一次，和封面一圈对齐，不会出现反光比封面先复位的错觉。
- 歌词右侧滚动，跟随播放进度。
- 播放列表按钮常驻，打开面板会自动定位到当前播放的那首。

播放态实测约 1.2% 单核（4K 屏、200% 缩放、整窗重绘），暂停且唱臂归位后没有常驻定时器。

### 2. 中文界面与品牌

- 显示名改成「始终音乐」，窗口标题、任务管理器、exe 图标和 VERSIONINFO 都是这个名字，可执行文件叫 `shizhong-music-player.exe`。
- 顶栏换成自家品牌图标，浅色主题配了一套 77 个线宽 1.5 的 svg 图标。
- 中文文案逐条校对过。

包名跟着上游，`[package] name = "hummingbird"`，对外显示的名字全靠 `[[bin]] name` 和翻译键 `APP_NAME`，这样上游改 Cargo.toml 时几乎不会冲突。数据目录由 `src/paths.rs` 顶部的三个常量决定（`com` / `youshiyouzhong` / `shizhong-music-player`），想换目录只改这三行，不用动上游那套路径代码。

### 3. 主题

设置里的主题从两档变成三档：跟随系统、深色、浅色。

选「跟随系统」时监听注册表的 `AppsUseLightTheme`，系统切换深浅色，界面立刻跟着变，不用重启。浅色主题 `Light.json` 编进二进制，首次启动写到用户的 themes 目录，之后可以自己改。

### 4. 窗口行为

- 四边八方向拖动缩放，绕开系统边框自己算。
- Windows 上的「最大化」不走系统：系统最大化只按工作区算，任务栏那条永远空着。这里改成无边框全屏铺满整块屏，任务栏一并盖住，再点一次回到原来的窗口尺寸。

### 5. 其他

- 标签读不出来时走 GBK 兜底，不会整页乱码。
- 图片有 64 MB LRU 缓存，缩略图不重复解码。
- 库页、设置页、关于页跟着主题换色。

## 上游功能

这些是 Hummingbird 自带、本分支保留的：

- FLAC、MP3、OGG Vorbis、Opus、AAC、WAV 播放
- SQLite 曲库，支持目录扫描与增量更新
- 模糊搜索
- 播放列表
- 歌词
- ReplayGain
- 图形化参数均衡器
- Last.fm 与 ListenBrainz 打点
- Discord RPC
- 主题热重载
- 桌面集成

## 构建

Windows（MSVC 工具链）上验证过，Rust 用 `rust-toolchain.toml` 里指定的 stable：

```powershell
git clone https://github.com/youshiyouzhong/shizhong-music-player
cd shizhong-music-player
cargo build --release
```

产物是 `target\release\shizhong-music-player.exe`，约 41 MB（release 配置为 `opt-level = "s"`、`lto = "thin"`、`strip = "symbols"`）。

Linux 和 macOS 上游仍然支持，本分支没有在这两个平台上编过。

Last.fm 打点需要环境变量 `LASTFM_API_KEY` 和 `LASTFM_API_SECRET`，也可以写在项目根目录的 `.env` 里。没有这两个键照样能编能放，只是打不了点。

完整的依赖与平台说明见 [docs/building.md](docs/building.md)。

## 数据目录

```
%APPDATA%\youshiyouzhong\shizhong-music-player\data\
├── library.db             曲库（SQLite）
├── settings.json          设置
├── app_data.json          窗口尺寸、最大化状态
├── playback_session.json  上次播到哪
├── scan_record.hsr        扫描记录
└── themes\                主题文件
```

想重置就删掉整个 `data` 目录，代价是曲库要重新扫描。从旧目录（`%APPDATA%\mailliw\hummingbird\data`）搬过来时整目录复制到新位置即可，文件名保持原样。

日志单独放在 `%LOCALAPPDATA%\youshiyouzhong\shizhong-music-player\logs\shizhong.log`，不跟数据文件混在一起。单个文件 1 MB 轮转，保留最近 4 个。

## 已知限制

- 双击标题栏还是 Windows 自带的最大化，只铺到工作区，不盖任务栏。要整屏就点右上角那颗最大化按钮。原因是标题栏拖动依赖 GPUI 的 `WindowControlArea::Drag`，Windows 后端没实现 `start_window_move`，自绘拖动做不了。
- 封面的 150 帧预存约占 120 MB 内存。想省内存就调小 `now_playing.rs` 里的 `COVER_FRAME_COUNT`，帧少一点转起来会略微跳。
- 旧曲库里如果有 GBK 编码的标签，显示会走兜底替换，不能保证完全正确。
- 只在 Windows 上编译验证过。

## 目录结构

```
src/ui/now_playing.rs          播放页本体（唱片机、唱臂、播放列表、迷你布局）
src/ui/now_playing/lyrics.rs   播放页歌词滚动
src/ui/components/window_resize.rs  无边框窗口拖拽缩放
assets/themes/Light.json       浅色主题
assets/icons/light/            77 个浅色图标
res/                           exe 图标与 VERSIONINFO
docs/改动记录.md               每一轮改动的动机、做法和实测数据
```

## 致谢与许可

上游 Hummingbird 由 william341 等人开发，Apache-2.0 许可，本分支同样遵循该许可。
上游地址：[GitHub](https://github.com/hummingbird-player/hummingbird)、[git.mailliw.org](https://git.mailliw.org/hummingbird/hummingbird)。

改动过程与实测数据见 [docs/改动记录.md](docs/改动记录.md)。
