//! 全屏「正在播放」页（QQ 音乐风格）。
//!
//! 两种形态：大窗时左唱片 + 右歌词，小窗（宽 < 560）时收成唱片/标题/歌词/控制竖排。
//! 歌词走真实 LRC（见 `now_playing/lyrics.rs`），进度、播放控制、随机、循环、音量全部接
//! `PlaybackInfo` / `PlaybackInterface`。

mod lyrics;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::{
    library::{
        db::tracks,
        types::{Track, table::TrackColumn},
    },
    playback::{
        events::RepeatState, interface::PlaybackInterface, queue::QueueItemData,
        thread::PlaybackState,
    },
    ui::{
        app::Pool,
        components::{
            icons::{
                CHEVRON_DOWN_THIN, CROSS, MAXIMIZE, MINIMIZE, MUSIC, NEXT_TRACK, PAUSE, PLAY,
                PLAYLIST, PREV_TRACK, REPEAT, REPEAT_ONE_MARK, REPEAT_SEQ, SHUFFLE, VOLUME,
                VOLUME_OFF, icon,
            },
            managed_image::{ManagedImageKey, load_pixels, managed_image},
            slider::slider,
            window_resize,
        },
        global_actions::{Next, PlayPause, Previous},
        models::{Models, PlaybackInfo},
        now_playing::lyrics::NowPlayingLyrics,
        theme::Theme,
    },
};

/// 低于这个宽度就切到迷你布局。
const COMPACT_THRESHOLD: f32 = 560.0;
const MINI_SIZE: (f32, f32) = (360.0, 560.0);

/// 唱片机几何（全部按卡片宽/高的比例，改卡片大小不用改这里）。
const RECORD_CX: f32 = 0.500; // 唱片圆心 x / 卡宽（居中）
const RECORD_CY: f32 = 0.500; // 唱片圆心 y / 卡高（居中）
const RECORD_R: f32 = 0.420; // 唱片半径 / 卡高
const PIVOT_X: f32 = 0.890; // 唱臂转轴 x / 卡宽（往外挪：转轴离盘面越远，臂越长）
const PIVOT_Y: f32 = 0.205; // 唱臂转轴 y / 卡高（提到盘子上沿外侧，臂才够长，接头上面还要留帽子的位置）
/// 落针点落在盘面半径的哪个位置（1.0 是压在盘边，0.7 是贴着封面，0.85 正好在两者中间）。
const LAND_RATIO: f32 = 0.85;
/// 停机时唱臂从落针位置往右上方抬开多少度。
const ARM_LIFT_DEG: f32 = 34.0;
/// 一圈 10 秒。早先 85°/s，后来减半到 42.5，再放到 36，慢慢转更耐看。
const RECORD_DEG_PER_SEC: f32 = 36.0;
/// 唱臂落下 / 抬起一次要多久。
const ARM_SWING_SECS: f32 = 0.32;
/// 卡片宽高比（唱片机和真机一样是横着放的一台）。
const DECK_RATIO: f32 = 1.42 / 1.12;
/// 封面占唱片盘面的比例（0.7 时封面面积差不多占盘面一半，留出一圈宽黑胶边）。
const LABEL_RATIO: f32 = 0.70;
/// 转封面用的方图边长（像素）。就按盘上显示的大小（约 355 逻辑像素）来，别糊也别浪费。
const COVER_PIXELS: u32 = 448;
/// 整圈预转成多少张静止帧，播放时按角度直接查表，不再做任何像素运算。
///
/// 早先的做法是「只留当前这一张，角度走够 2.4° 就在 CPU 上现转一张」：常驻内存只要 0.8 MB，
/// 但播放态每秒要重采样 15 次、每次 3～4 ms，单核长期占用几个百分点，外加 15 次/秒的
/// 0.8 MB 位图重新上传 GPU。GPUI 的位图没有任意角度贴图能力，所以这本质是个二选一。
///
/// 现在明确选「多占内存、不占 CPU」：整圈预转，换歌时在后台一次性转完，之后每帧只改下标。
/// 帧数同时决定播放期间的重绘频率：36°/s 的转速下 150 帧是 15 fps，100 帧是 10 fps。
///
/// 定在 100 帧是因为唱片这块画面每帧要重画盘体、8 道沟槽、两道描边、标签环和两段反光弧，
/// 合计一千三百多段曲线。没有 GPU 加速时单帧能到三十毫秒，15 fps 恰好把 CPU 顶满。
/// 10 fps 肉眼看不出比 15 fps 顿多少，每秒少画三分之一，内存也从 120 MB 降到 80 MB。
const COVER_FRAME_COUNT: u32 = 100;
/// 相邻两帧相差多少度。
const COVER_STEP_DEG: f32 = 360.0 / COVER_FRAME_COUNT as f32;
/// 播放时推进转速的定时器间隔（毫秒）。
/// 不用 `on_next_frame` 跟着屏幕刷新率跑：这块屏 240 Hz，每秒会排 240 次重绘，
/// 光是重画整个播放页就吃掉几个点的 CPU，跟旋转一张图没关系。
/// 16 ms 醒一次，跨过帧边界才 notify，实际重绘频率由 `COVER_FRAME_COUNT` 决定（现在 10 fps）。
const COVER_TICK_MS: u64 = 16;

/// 封面主色缓存：封面 key → 盘面主色。
///
/// 以前是进播放页才开始解码算色，盘面先按黑胶画一帧、几百毫秒后才跳成彩色，
/// 慢的那一下很割裂。现在歌曲一换（哪怕还没进播放页）就先在后台把颜色取出来存这儿，
/// 真正进页面时直接命中，第一帧就是最终配色。
#[derive(Default)]
struct DiscTints(HashMap<ManagedImageKey, Rgba>);

impl Global for DiscTints {}

/// 查缓存里有没有这张封面的主色。
fn cached_tint(key: &ManagedImageKey, cx: &App) -> Option<Rgba> {
    cx.try_global::<DiscTints>()
        .and_then(|cache| cache.0.get(key).copied())
}

pub struct NowPlaying {
    visible: Entity<bool>,
    /// 进入小窗前的大窗尺寸，以及当时是否处于最大化。
    restore_size: Option<(Size<Pixels>, bool)>,
    lyrics: Entity<NowPlayingLyrics>,
    focus_handle: FocusHandle,
    /// 进入播放页后要把键盘焦点抓过来，抓不到就再试几帧（Esc/M/F 依赖它）。
    focus_retries: u8,
    /// 上一次渲染时的窗口尺寸：尺寸一变（比如切小窗）焦点会掉，需要重新抓。
    last_bounds: Option<(f32, f32)>,
    /// 唱片当前转到的角度（度）。
    record_angle: f32,
    /// 唱臂落针进度：0 抬离唱片，1 落到唱片上。
    arm: f32,
    last_tick: Option<Instant>,
    /// 当前封面来自哪张图，换歌了要重转。
    cover_key: Option<ManagedImageKey>,
    /// 预转好的整圈帧，播放时按角度查表，不再做像素运算。
    cover_frames: Option<Arc<CoverFrames>>,
    /// 上一次画出去的是第几帧。角度每走一步都算，只有跨过帧边界才通知重绘。
    last_frame_index: usize,
    /// 推进转速的定时器。播放中常驻，暂停且唱臂落回来后自己退出。
    ticker: Option<Task<()>>,
    /// 从封面里取出来的主色：黑胶盘体、盘边、标签外圈都按它调色，换歌就跟着换。
    disc_tint: Option<Rgba>,
    /// 右侧「播放列表」面板是不是展开着。
    playlist_open: bool,
    /// 底部「播放模式」气泡菜单是不是展开着。
    mode_open: bool,
    /// 曲库歌曲，打开面板时从数据库读一次（每开一次重读，扫完新歌也能看到）。
    playlist: Option<Arc<Vec<PlaylistEntry>>>,
    playlist_loading: bool,
    playlist_scroll: UniformListScrollHandle,
    /// 刚打开面板、还没把列表滚到当前播放那首。滚一次就清掉，别跟用户抢滚动条。
    playlist_scroll_current: bool,
}

/// 播放列表里的一行：只留列表要显示的东西，播放时再拼回 `QueueItemData`。
#[derive(Clone)]
struct PlaylistEntry {
    id: Option<i64>,
    album_id: Option<i64>,
    location: PathBuf,
    title: SharedString,
    artist: Option<SharedString>,
    duration: u64,
}

impl PlaylistEntry {
    fn from_track(track: Track) -> Self {
        Self {
            id: Some(track.id),
            album_id: track.album_id,
            location: track.location,
            title: track.title.0.clone(),
            artist: track.artist_names.map(|names| names.0.clone()),
            duration: track.duration.max(0) as u64,
        }
    }
}

/// 一张封面原图的像素（BGR 顺序，alpha 在最后，跟 GPUI 保持一致）。
struct CoverSource {
    width: f32,
    height: f32,
    pixels: Vec<u8>,
    /// 居中裁出来的正方形边长，圆里只看得到这块。
    side: f32,
    left: f32,
    top: f32,
}

impl CoverSource {
    fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        let side = width.min(height) as f32;
        Self {
            width: width as f32,
            height: height as f32,
            pixels,
            side,
            left: (width as f32 - side) / 2.0,
            top: (height as f32 - side) / 2.0,
        }
    }

    /// 取封面中间那块的平均色（饱和度补一点，灰图也能撑起盘面）。
    /// 黑胶盘体、盘边、标签外圈的深浅都是从这个色里调出来的。
    fn average_color(&self) -> Rgba {
        const SAMPLES: usize = 24;
        let (mut r, mut g, mut b, mut weight) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for j in 0..SAMPLES {
            for i in 0..SAMPLES {
                let x = (self.left + self.side * (i as f32 + 0.5) / SAMPLES as f32) as usize;
                let y = (self.top + self.side * (j as f32 + 0.5) / SAMPLES as f32) as usize;
                let o = (y * self.width as usize + x) * 4;
                let Some(px) = self.pixels.get(o..o + 4) else {
                    continue;
                };
                let a = f32::from(px[3]) / 255.0;
                // 像素是 BGRx
                b += f32::from(px[0]) * a;
                g += f32::from(px[1]) * a;
                r += f32::from(px[2]) * a;
                weight += a;
            }
        }
        if weight <= 0.0 {
            return rgba(0x8a93a0ff);
        }
        let (r, g, b) = (r / weight / 255.0, g / weight / 255.0, b / weight / 255.0);
        // 灰扑扑的封面取出来的色会很脏，按偏离灰的程度往回拉一把
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
        let boost = if sat < 0.5 {
            1.0 + (0.5 - sat) * 2.4
        } else {
            1.0
        };
        let mid = (max + min) / 2.0;
        let channel = |c: f32| (mid + (c - mid) * boost).clamp(0.0, 1.0);
        Rgba {
            r: channel(r),
            g: channel(g),
            b: channel(b),
            a: 1.0,
        }
    }
}

/// 预转好的整圈封面帧。角度进来只查下标，播放时不做任何像素运算。
struct CoverFrames {
    frames: Vec<Arc<RenderImage>>,
}

impl CoverFrames {
    fn new(frames: Vec<Arc<RenderImage>>) -> Self {
        Self { frames }
    }

    /// 按角度取一帧。角度是连续累加的（会超过 360），先归一化再取整。
    fn frame_for(&self, angle: f32) -> Option<Arc<RenderImage>> {
        self.frames
            .get(frame_index(angle, self.frames.len()))
            .cloned()
    }
}

/// 角度映射到帧下标：先归一化到 [0, 360)，再按 `COVER_STEP_DEG` 四舍五入。
/// 四舍五入而不是截断，是为了让画面落在「最接近这个角度」的那一帧上，少半帧滞后。
fn frame_index(angle: f32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let normalized = angle.rem_euclid(360.0);
    let idx = (normalized / COVER_STEP_DEG + 0.5) as usize;
    idx % len
}

/// 在后台线程把整圈一次转完，返回 `count` 张 `size×size` 的 BGRx 位图。
fn build_cover_frames(src: &CoverSource, size: u32, count: u32) -> Vec<Arc<RenderImage>> {
    let mut frames = Vec::with_capacity(count as usize);
    let mut buffer: Vec<u8> = Vec::new();
    for i in 0..count {
        rotate_cover(src, size, COVER_STEP_DEG * i as f32, &mut buffer);
        let pixels = std::mem::take(&mut buffer);
        let Some(square) = image::RgbaImage::from_raw(size, size, pixels) else {
            continue;
        };
        frames.push(Arc::new(RenderImage::new(vec![image::Frame::new(square)])));
    }
    frames
}

/// 两个颜色按 `t` 混一下（0 是 a，1 是 b）。
fn mix_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

const COLOR_WHITE: Rgba = Rgba {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};

const COLOR_BLACK: Rgba = Rgba {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};

impl NowPlaying {
    pub fn new(cx: &mut App, visible: Entity<bool>) -> Entity<Self> {
        if cx.try_global::<DiscTints>().is_none() {
            cx.set_global(DiscTints::default());
        }
        let lyrics = NowPlayingLyrics::new(&mut *cx);
        let focus_handle = cx.focus_handle();
        let entity = cx.new(move |cx| {
            cx.observe(&visible, move |this: &mut NowPlaying, visible, cx| {
                if *visible.read(cx) {
                    this.focus_retries = 0;
                }
                cx.notify();
            })
            .detach();

            // 播放状态、进度、音量这些变了页面要跟着重绘（唱片机、进度条、按钮点亮都靠它）
            let info = cx.try_global::<PlaybackInfo>().cloned();
            if let Some(info) = info {
                cx.observe(&info.playback_state, |_, _, cx| cx.notify())
                    .detach();
                cx.observe(&info.position, |_, _, cx| cx.notify()).detach();
                cx.observe(&info.duration, |_, _, cx| cx.notify()).detach();
                cx.observe(&info.current_track, |this: &mut NowPlaying, track, cx| {
                    // 换歌立刻在后台把封面帧和主色都备好，播放页开没开都一样转，
                    // 这样按下播放的那一刻图片就是转着的
                    let key = track
                        .read(cx)
                        .as_ref()
                        .map(|track| ManagedImageKey::TrackFile(track.get_path().clone()));
                    this.sync_cover(key, cx);
                    cx.notify();
                })
                .detach();
                cx.observe(&info.volume, |_, _, cx| cx.notify()).detach();
                cx.observe(&info.shuffling, |_, _, cx| cx.notify()).detach();
                cx.observe(&info.repeating, |_, _, cx| cx.notify()).detach();
            }

            Self {
                visible,
                restore_size: None,
                lyrics,
                focus_handle,
                focus_retries: 0,
                last_bounds: None,
                record_angle: 0.0,
                arm: 0.0,
                last_tick: None,
                cover_key: None,
                cover_frames: None,
                last_frame_index: 0,
                ticker: None,
                disc_tint: None,
                playlist_open: false,
                mode_open: false,
                playlist: None,
                playlist_loading: false,
                playlist_scroll: UniformListScrollHandle::new(),
                playlist_scroll_current: false,
            }
        });

        // 启动时就在播某首歌（或者页面常开）的情况：进场前就把封面连旋转帧一起备好，
        // 这样一进播放页图片就是转着的，不用等。
        let key = cx
            .try_global::<PlaybackInfo>()
            .and_then(|info| info.current_track.read(cx).as_ref().cloned())
            .map(|track| ManagedImageKey::TrackFile(track.get_path().clone()));
        entity.update(cx, |this, cx| this.sync_cover(key, cx));
        entity
    }

    /// 换歌 / 首次进场时把封面取回来，顺手把整圈帧烘好。
    /// 帧在后台阻塞线程一次转完（150 张），转完就把底片丢掉，之后播放只剩下标查表。
    fn sync_cover(&mut self, key: Option<ManagedImageKey>, cx: &mut Context<Self>) {
        if self.cover_key == key {
            return;
        }
        self.cover_key = key.clone();
        if let Some(old) = self.cover_frames.take() {
            crate::ui::util::drop_images_from_app(cx, old.frames.clone());
        }
        // 这张封面之前算过色（换歌时预取过、或上次进过播放页）就直接上色，
        // 第一帧就是最终颜色，不会先黑一下再变。
        self.disc_tint = key.as_ref().and_then(|key| cached_tint(key, cx));
        let Some(key) = key else {
            return;
        };
        let pool = cx.global::<Pool>().0.clone();
        cx.spawn(async move |this, cx| {
            let Some((width, height, pixels)) = load_pixels(&key, pool, COVER_PIXELS * 2).await
            else {
                return;
            };
            let source = Arc::new(CoverSource::new(width, height, pixels));
            // 主色只要采 24×24 个点，几乎不耗时
            let tint = source.average_color();
            // 整圈 150 张一次转完，放在阻塞线程池里跑，别占着异步执行器
            let frames_src = source.clone();
            let frames = crate::RUNTIME
                .spawn_blocking(move || {
                    build_cover_frames(&frames_src, COVER_PIXELS, COVER_FRAME_COUNT)
                })
                .await
                .unwrap_or_default();
            this.update(cx, |this, cx| {
                this.remember_tint(key.clone(), tint, cx);
                if this.cover_key.as_ref() == Some(&key) {
                    this.disc_tint = Some(tint);
                    this.cover_frames = Some(Arc::new(CoverFrames::new(frames)));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// 主色记进缓存，同一张封面下次（换回来、重进页面）直接命中。
    fn remember_tint(&mut self, key: ManagedImageKey, tint: Rgba, cx: &mut Context<Self>) {
        cx.global_mut::<DiscTints>().0.insert(key, tint);
    }

    /// 唱片转动 + 唱臂落下/抬起的逐帧推进。
    /// 返回这一帧有没有肉眼可见的变化：跨过了封面帧边界，或者唱臂还在动。
    /// 没有变化就不该 notify，否则高刷屏上会把「转没转」变成每秒几百次整窗重绘。
    fn advance(&mut self, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let dt = self
            .last_tick
            .map(|last| now.saturating_duration_since(last).as_secs_f32())
            .unwrap_or(0.016)
            .min(0.1);
        self.last_tick = Some(now);

        let playing = cx
            .try_global::<PlaybackInfo>()
            .map(|info| *info.playback_state.read(cx) == PlaybackState::Playing)
            .unwrap_or(false);

        if playing {
            self.record_angle = (self.record_angle + dt * RECORD_DEG_PER_SEC) % 360.0;
        }

        let arm_before = self.arm;
        let target = if playing { 1.0 } else { 0.0 };
        let step = dt / ARM_SWING_SECS;
        self.arm = if self.arm < target {
            (self.arm + step).min(target)
        } else {
            (self.arm - step).max(target)
        };

        // 封面帧是预存的，这里只算下标，一帧都不用转，像素运算为零
        let frame = frame_index(self.record_angle, COVER_FRAME_COUNT as usize);
        let frame_changed = frame != self.last_frame_index;
        if frame_changed {
            self.last_frame_index = frame;
        }
        frame_changed || (self.arm - arm_before).abs() > 0.001
    }

    /// 需不需要继续定时推进：只有正在播（且页面可见）才留定时器。
    fn wants_ticks(&self, cx: &Context<Self>) -> bool {
        let playing = cx
            .try_global::<PlaybackInfo>()
            .map(|info| *info.playback_state.read(cx) == PlaybackState::Playing)
            .unwrap_or(false);
        playing && *self.visible.read(cx)
    }

    /// 起一个 16 ms 的推进循环。已经在跑就什么都不做，暂停且唱臂落回后它自己退出。
    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(COVER_TICK_MS))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.advance(cx) {
                            cx.notify();
                        }
                        this.wants_ticks(cx)
                    })
                    .unwrap_or(false);
                if !keep_going {
                    this.update(cx, |this, _| this.ticker = None).ok();
                    break;
                }
            }
        }));
    }

    /// 打开右侧播放列表：第一次点开就去曲库读一遍，之后每次打开都刷新一次。
    fn open_playlist(&mut self, cx: &mut Context<Self>) {
        self.playlist_open = true;
        // 面板一出来就滚到正在播放那首，886 首的库从头翻太费劲
        self.playlist_scroll_current = true;
        self.load_playlist(cx);
        cx.notify();
    }

    /// 切到某个播放模式：底层只有「随机开关」和「循环状态」两个东西，
    /// 目标跟当前不一致时才去动那个开关，避免无谓地把队列重新打乱。
    fn set_mode(&mut self, mode: PlayMode, cx: &mut Context<Self>) {
        let shuffling = {
            let info = cx.global::<PlaybackInfo>().clone();
            *info.shuffling.read(cx)
        };

        let interface = cx.global::<PlaybackInterface>();
        if mode.shuffling() != shuffling {
            interface.toggle_shuffle();
        }
        interface.set_repeat(mode.repeating());

        self.mode_open = false;
        cx.notify();
    }

    fn load_playlist(&mut self, cx: &mut Context<Self>) {
        if self.playlist_loading {
            return;
        }
        self.playlist_loading = true;
        let pool = cx.global::<Pool>().0.clone();

        cx.spawn(async move |this, cx| {
            let task = crate::RUNTIME.spawn(async move {
                tracks()
                    .sort_asc(TrackColumn::Title)
                    .fetch_list(&pool)
                    .await
            });

            let entries = match task.await {
                Ok(Ok(rows)) => Some(cx.update(move |cx| {
                    rows.into_iter()
                        .filter(|track| {
                            crate::ui::availability::is_track_path_available(cx, &track.location)
                        })
                        .map(PlaylistEntry::from_track)
                        .collect::<Vec<_>>()
                })),
                _ => None,
            };

            this.update(cx, |this, cx| {
                this.playlist_loading = false;
                if let Some(entries) = entries {
                    this.playlist = Some(Arc::new(entries));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 右侧选歌面板：标题 + 曲库列表。点某一首，就把整份曲库当队列、从这首开始放。
    #[allow(clippy::too_many_arguments)]
    fn playlist_panel(
        &self,
        panel_w: f32,
        height: f32,
        current: Option<PathBuf>,
        text: Rgba,
        muted: Rgba,
        accent: Rgba,
        tint: Tint,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const ROW_H: f32 = 54.0;

        let total = self.playlist.as_ref().map_or(0, |list| list.len());

        let content: AnyElement = match self.playlist.clone() {
            Some(list) if !list.is_empty() => {
                let scroll = self.playlist_scroll.clone();
                uniform_list("np-playlist", list.len(), move |range, _window, _cx| {
                    let mut rows = Vec::with_capacity(range.len());
                    for idx in range {
                        let Some(entry) = list.get(idx) else { continue };
                        let is_current =
                            current.as_ref().is_some_and(|path| path == &entry.location);
                        let queue_source = list.clone();
                        // 曲库里的歌大多带自己的内嵌封面（扫描时存进 artwork 表），
                        // 直接按 track id 取比按文件找同目录封面准得多
                        let thumb_key = match entry.id {
                            Some(id) => ManagedImageKey::Track(id),
                            None => ManagedImageKey::TrackFile(entry.location.clone()),
                        };
                        let duration = entry.duration;

                        rows.push(
                            div()
                                .id(("np-playlist-row", idx))
                                .h(px(ROW_H))
                                .w_full()
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .rounded(px(8.0))
                                .cursor_pointer()
                                .when(is_current, |this| this.bg(tint.panel_current))
                                .hover(move |style| style.bg(tint.hover))
                                .on_click(move |_, _, cx| {
                                    let items: Vec<QueueItemData> = queue_source
                                        .iter()
                                        .map(|entry| {
                                            QueueItemData::new(
                                                cx,
                                                entry.location.clone(),
                                                entry.id,
                                                entry.album_id,
                                            )
                                        })
                                        .collect();
                                    let playback = cx.global::<PlaybackInterface>();
                                    playback.replace_queue_with_index(items, idx);
                                    playback.play();
                                })
                                .child(
                                    div()
                                        .relative()
                                        .flex_shrink_0()
                                        .size(px(34.0))
                                        .rounded(px(6.0))
                                        .overflow_hidden()
                                        .bg(tint.empty_art)
                                        // 没有封面时露出底下这个小音符，有封面时被盖住
                                        .child(
                                            div()
                                                .absolute()
                                                .size_full()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    icon(MUSIC)
                                                        .size(px(14.0))
                                                        .text_color(tint.empty_art_icon),
                                                ),
                                        )
                                        .child(
                                            managed_image(("np-playlist-thumb", idx), thumb_key)
                                                .thumb()
                                                .object_fit(ObjectFit::Cover)
                                                .size_full(),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if is_current { accent } else { text })
                                                .child(entry.title.clone()),
                                        )
                                        .when_some(entry.artist.clone(), |this, artist| {
                                            this.child(
                                                div()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .text_size(px(11.0))
                                                    .text_color(muted)
                                                    .child(artist),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.0))
                                        .text_color(muted)
                                        // 库里存的是秒，format_duration 吃毫秒
                                        .child(format_duration(duration * 1000)),
                                ),
                        );
                    }
                    rows
                })
                .w_full()
                .flex_1()
                .min_h(px(0.0))
                .track_scroll(&scroll)
                .into_any_element()
            }
            _ => div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .child(div().text_size(px(12.0)).text_color(muted).child(
                    if self.playlist.is_some() {
                        "曲库里还没有歌曲"
                    } else {
                        "正在读取曲库…"
                    },
                ))
                .into_any_element(),
        };

        div()
            .id("np-playlist-panel")
            // 面板压在歌词栏上面：把这块地的滚轮/点击拦住，别让歌词跟着一起滚
            .occlude()
            .absolute()
            .top(px(0.0))
            .right(px(0.0))
            .w(px(panel_w))
            .h(px(height))
            .flex()
            .flex_col()
            .bg(tint.panel)
            .border_1()
            .border_color(tint.card_border)
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.0))
                    .pt(px(14.0))
                    .pb(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(text)
                                    .child("播放列表"),
                            )
                            .child(div().text_size(px(11.0)).text_color(muted).child(
                                if total > 0 {
                                    format!("曲库共 {total} 首")
                                } else {
                                    "从曲库选歌播放".to_string()
                                },
                            )),
                    )
                    .child(icon_button(
                        "np-playlist-close",
                        CROSS,
                        28.0,
                        muted,
                        tint.close_hover,
                        cx.listener(|this, _, _, cx| {
                            this.playlist_open = false;
                            cx.notify();
                        }),
                    )),
            )
            .child(div().h(px(1.0)).w_full().bg(tint.card_border))
            .child(content)
            .into_any_element()
    }

    /// 小窗 / 还原。尺寸都按逻辑像素传，缩放交给平台。
    fn toggle_mini(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = window.bounds().size;

        if current.width.as_f32() < COMPACT_THRESHOLD {
            let (restore, was_maximized) = self
                .restore_size
                .take()
                .unwrap_or((size(px(1024.0), px(700.0)), false));
            window.resize(restore);
            if was_maximized {
                // 恢复成普通窗口最大化（只铺到工作区），不是全屏
                window.zoom_window();
            }
            // `resize` 只改窗口不改画面，必须主动要一帧按新宽度重排
            window.refresh();
            cx.notify();
            return;
        }

        // GPUI 的 is_maximized() 在无边框窗口上不可靠，宽度接近屏幕宽度就按最大化处理：
        // 直接 resize 一个最大化窗口会被 Windows 当成"最小化"扔到屏幕外。
        let display_width = window
            .display(cx)
            .map(|display| display.visible_bounds().size.width.as_f32())
            .unwrap_or(current.width.as_f32());
        let looks_maximized = window.is_maximized()
            || window.is_fullscreen()
            || current.width.as_f32() >= display_width * 0.92;
        self.restore_size = Some((current, looks_maximized));

        let target = size(px(MINI_SIZE.0), px(MINI_SIZE.1));
        if looks_maximized {
            if window.is_fullscreen() {
                window.toggle_fullscreen();
                // 退出全屏是异步的，等下一帧再改尺寸
                cx.on_next_frame(window, move |_, window, _| window.resize(target));
            } else {
                // 必须先真正解除最大化再缩尺寸。这里原来调的是 `zoom_window()`，
                // 而它发的是 `ShowWindowAsync(SW_MAXIMIZE)`：对一个已经最大化的窗口
                // 等于再最大化一次，`WS_MAXIMIZE` / `IsZoomed` 一直留着。接下来
                // `resize` 只把尺寸改成 360×560，系统眼里它还是「最大化窗口」，
                // 于是标题栏拖不动、边缘也不给缩放（缩放里 `is_maximized()` 一挡就返回）。
                // `restore_window` 走同步 `SW_RESTORE` 并刷新一帧，之后可以直接 resize。
                window_resize::restore_window(window);
                window.resize(target);
            }
        } else {
            window.resize(target);
        }
        window.refresh();
        cx.notify();
    }
}

impl Render for NowPlaying {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 首帧元素还没进焦点树，focus 会落空；窗口尺寸一变焦点也会掉，都重试几帧
        let bounds = window.bounds().size;
        let bounds_key = (bounds.width.as_f32(), bounds.height.as_f32());
        if self.last_bounds != Some(bounds_key) {
            self.last_bounds = Some(bounds_key);
            self.focus_retries = 0;
        }

        if self.focus_retries < 30 && !self.focus_handle.is_focused(window) {
            self.focus_retries += 1;
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }

        let (
            text,
            muted,
            background,
            surface,
            elevated,
            divider,
            toggled,
            repeat_one,
            tint,
            win_hover,
            win_active,
            close_hover,
            close_active,
        ) = {
            let theme = cx.global::<Theme>();
            (
                theme.text,
                theme.text_secondary,
                theme.background_primary,
                theme.background_secondary,
                theme.elevated_background,
                theme.elevated_border_color,
                theme.playback_button_toggled,
                theme.playback_button_repeat_one,
                Tint::from_theme(theme),
                theme.window_button_hover,
                theme.window_button_active,
                theme.close_button_hover,
                theme.close_button_active,
            )
        };

        let playback_info = cx.global::<PlaybackInfo>().clone();
        let is_playing = *playback_info.playback_state.read(cx) == PlaybackState::Playing;
        let position_ms = *playback_info.position.read(cx);
        let duration_ms = *playback_info.duration.read(cx);
        let shuffling = *playback_info.shuffling.read(cx);
        let repeating = *playback_info.repeating.read(cx);
        let volume = *playback_info.volume.read(cx);
        let prev_volume = *playback_info.prev_volume.read(cx);

        let art_key = playback_info
            .current_track
            .read(cx)
            .as_ref()
            .map(|track| ManagedImageKey::TrackFile(track.get_path().clone()));

        // 换歌就把封面原图重新取一份回来备着，等着按角度转
        self.sync_cover(art_key.clone(), cx);

        let (title, artist) = {
            let models = cx.global::<Models>();
            let metadata = models.metadata.read(cx);
            let clean = |value: &Option<String>| value.clone().filter(|v| !v.trim().is_empty());
            let stem = playback_info
                .current_track
                .read(cx)
                .as_ref()
                .and_then(|track| track.get_path().file_stem())
                .map(|stem| stem.to_string_lossy().into_owned());
            let artist = clean(&metadata.artist).or_else(|| {
                metadata
                    .artists
                    .first()
                    .cloned()
                    .filter(|value| !value.trim().is_empty())
            });
            match stem {
                Some(stem) => (clean(&metadata.name).unwrap_or(stem), artist),
                None => ("未在播放".to_string(), None),
            }
        };

        // bounds 已经是逻辑像素，直接按它排布
        let viewport = window.bounds().size;
        let width = viewport.width.as_f32();
        let height = viewport.height.as_f32();
        let compact = width < COMPACT_THRESHOLD;

        // 排布用的尺寸直接写进标题，方便外部核对「窗口多大 / 按多大排」是否一致
        if std::env::var_os("HUMMINGBIRD_DEBUG_SIZE").is_some() {
            static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
            let vp = window.viewport_size();
            window.set_window_title(&format!(
                "b{}x{} v{}x{} c{} f{}",
                width as i32,
                height as i32,
                vp.width.as_f32() as i32,
                vp.height.as_f32() as i32,
                compact,
                n
            ));
        }

        let pad_x = if compact {
            (width * 0.05).clamp(14.0, 24.0)
        } else {
            (width * 0.045).clamp(32.0, 64.0)
        };
        let pad_y = if compact { 10.0 } else { 18.0 };
        // 标题栏就跟主界面一条线：横竖都从窗口内沿 6px 起、30px 高，
        // 这样右上角那三颗按钮跟主界面标题栏的按钮压在同一条线上
        let head_top = 6.0_f32;
        let head_h = 30.0_f32;
        // 右上角三颗窗口按钮横向占位：3 颗 30px + 2 条 3px 间距 + 内沿 6px
        const WIN_BUTTONS_RESERVE: f32 = 30.0 * 3.0 + 3.0 * 2.0 + 6.0;
        let body_pt = (pad_y - head_top).max(0.0);

        // 大窗时左边唱片、右边歌词各占一半：先把内容带宽等分成两份，再让唱片机吃满自己那半边
        let gap = (width * 0.05).clamp(28.0, 80.0);
        let band = (width - pad_x * 2.0).max(240.0);
        let half = ((band - gap) / 2.0).max(120.0);

        // 唱片机卡片的尺寸：宽高比固定，宽度放不下就按宽度收
        let (card_w, card_h) = if compact {
            let w = band.min((height * 0.36) * DECK_RATIO);
            (w, w / DECK_RATIO)
        } else {
            let h = (half / DECK_RATIO).min(height * 0.76).clamp(190.0, 900.0);
            (h * DECK_RATIO, h)
        };
        // 盘中封面直径：占盘面 90%，只留一圈细窄的唱片边
        let label_size = card_h * RECORD_R * 2.0 * LABEL_RATIO;

        let title_size = if compact {
            (width * 0.05).clamp(15.0, 20.0)
        } else {
            (height * 0.030).clamp(19.0, 32.0)
        };

        // 按当前角度查一帧出来贴，帧没烘好之前先由原图顶着
        let cover_now = self
            .cover_frames
            .as_ref()
            .and_then(|frames| frames.frame_for(self.record_angle));
        let disc = turntable(
            card_w,
            card_h,
            label_size,
            art_key.clone(),
            cover_now,
            self.record_angle,
            self.arm,
            self.disc_tint,
            tint,
        );

        let meta = div()
            .flex()
            .flex_col()
            .gap(px(if compact { 3.0 } else { 6.0 }))
            .child(
                div()
                    .max_w(px(width - pad_x * 2.0))
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_size(px(title_size))
                    .font_weight(FontWeight::BOLD)
                    .text_color(text)
                    .child(SharedString::from(title.clone())),
            )
            .when_some(artist.clone(), |this, artist| {
                this.child(
                    div()
                        .max_w(px(width - pad_x * 2.0))
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_size(px((title_size * 0.62).max(12.0)))
                        .text_color(muted)
                        .child(SharedString::from(artist)),
                )
            });

        let progress = progress_row(
            position_ms,
            duration_ms,
            if compact { 10.0 } else { 11.0 },
            muted,
        );

        // 底部那颗「播放模式」：图标跟着当前模式走，点一下从上方弹出气泡
        let mode_now = PlayMode::of(shuffling, repeating);
        let mode_size = if compact { 44.0 } else { 54.0 } * 0.74;
        let mode_btn = div()
            .id("now-playing-mode")
            .size(px(mode_size))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(|style| style.bg(tint.hover))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    // 这一下是点按钮的，别再往上传给根节点，否则它会把刚打开的菜单又收起来
                    cx.stop_propagation();
                    this.mode_open = !this.mode_open;
                    cx.notify();
                }),
            )
            .child(icon(mode_now.icon()).size(px(mode_size * 0.55)).text_color(
                if mode_now == PlayMode::RepeatOne {
                    repeat_one
                } else {
                    text
                },
            ));
        // 气泡宽、卡片底边到按钮顶边的空隙（尖角高 9，所以尾巴尖离按钮只剩 3）
        const MODE_CARD_W: f32 = 134.0;
        const MODE_GAP: f32 = 12.0;
        let mode_control = div()
            .relative()
            .flex_none()
            .child(mode_btn)
            .when(self.mode_open, |this| {
                // 在按钮水平中点、按钮顶边上方留 MODE_GAP 处钉一颗零尺寸锚点，
                // 卡片以锚点为中心左右各摊开半个卡宽 —— 这样卡片和尖角都正对按钮。
                this.child(
                    div()
                        .absolute()
                        .w(px(0.0))
                        .h(px(0.0))
                        .left(relative(0.5))
                        .bottom(px(mode_size + MODE_GAP))
                        .child(deferred(
                            div()
                                .absolute()
                                .left(px(-MODE_CARD_W * 0.5))
                                .bottom(px(0.0))
                                .child(mode_menu(
                                    MODE_CARD_W,
                                    text,
                                    elevated,
                                    divider,
                                    tint.hover,
                                    cx.listener(|this, _, _, cx| {
                                        this.set_mode(PlayMode::Shuffle, cx);
                                    }),
                                    cx.listener(|this, _, _, cx| {
                                        this.set_mode(PlayMode::Sequential, cx);
                                    }),
                                    cx.listener(|this, _, _, cx| {
                                        this.set_mode(PlayMode::RepeatOne, cx);
                                    }),
                                    cx.listener(|this, _, _, cx| {
                                        this.set_mode(PlayMode::RepeatAll, cx);
                                    }),
                                )),
                        )),
                )
            })
            .into_any_element();

        let transport = transport_row(
            if compact { 44.0 } else { 54.0 },
            is_playing,
            mode_control,
            text,
            background,
            tint,
        );

        let volume_block = volume_control(volume, prev_volume, text, muted, tint);

        let (body, bottom) = if compact {
            (
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .pt(px(body_pt))
                    .child(disc)
                    .child(meta)
                    .child(
                        div()
                            .flex_1()
                            .min_h(px(0.0))
                            .w_full()
                            .pb(px(6.0))
                            .child(self.lyrics.clone()),
                    )
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(progress)
                    .child(transport)
                    .into_any_element(),
            )
        } else {
            (
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(gap))
                    .pt(px(body_pt))
                    .child(
                        // 左半边：唱片机在自己的半格中间
                        div()
                            .w(px(half))
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(disc),
                    )
                    .child(
                        // 右半边：标题 + 歌词
                        div()
                            .w(px(half))
                            .min_h(px(0.0))
                            .h_full()
                            .flex()
                            .flex_col()
                            .gap(px(16.0))
                            .child(meta)
                            .child(div().flex_1().min_h(px(0.0)).child(self.lyrics.clone())),
                    )
                    .into_any_element(),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(18.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .items_center()
                                    .gap(px(12.0))
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .size(px(42.0))
                                            .rounded(px(8.0))
                                            .overflow_hidden()
                                            .bg(surface)
                                            .child(cover_image(art_key.clone(), 42.0, false, tint)),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .min_w(px(0.0))
                                            .child(
                                                div()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(text)
                                                    .child(SharedString::from(title)),
                                            )
                                            .when_some(artist.clone(), |this, artist| {
                                                this.child(
                                                    div()
                                                        .overflow_hidden()
                                                        .text_ellipsis()
                                                        .text_size(px(11.0))
                                                        .text_color(muted)
                                                        .child(SharedString::from(artist)),
                                                )
                                            }),
                                    ),
                            )
                            .child(transport)
                            .child(div().flex_1().flex().justify_end().child(volume_block)),
                    )
                    .child(progress)
                    .into_any_element(),
            )
        };

        // 右侧播放列表的面板宽度：大窗一张窄条，小窗尽量铺满
        let panel_w = if compact {
            (width * 0.9)
                .clamp(240.0, 360.0)
                .min((width - 24.0).max(200.0))
        } else {
            (width * 0.32).clamp(300.0, 380.0)
        };
        let current_path = playback_info
            .current_track
            .read(cx)
            .as_ref()
            .map(|track| track.get_path().clone());

        let toggle = playlist_button(
            text,
            tint,
            cx.listener(|this, _, _, cx| {
                if this.playlist_open {
                    this.playlist_open = false;
                } else {
                    this.mode_open = false;
                    this.open_playlist(cx);
                }
                cx.notify();
            }),
        );

        // 面板展开时按钮往左让到面板边上，窄窗（面板几乎铺满）放不下就不显示，
        // 面板标题栏右上角本来就有自己的关闭键
        let toggle_right = if self.playlist_open {
            panel_w + 12.0
        } else {
            12.0
        };
        let show_toggle = toggle_right + 46.0 <= width - 12.0;

        // 面板刚打开、列表也读出来了，把滚动条送到正在播放那一首（只送一次）
        if self.playlist_open && self.playlist_scroll_current {
            if let (Some(list), Some(path)) = (self.playlist.clone(), current_path.as_ref()) {
                if let Some(idx) = list.iter().position(|entry| &entry.location == path) {
                    self.playlist_scroll
                        .scroll_to_item(idx, ScrollStrategy::Center);
                    self.playlist_scroll_current = false;
                }
            }
        }
        let panel = if self.playlist_open {
            Some(self.playlist_panel(
                panel_w,
                height,
                current_path,
                text,
                muted,
                toggled,
                tint,
                cx,
            ))
        } else {
            None
        };

        // 播放中：16 ms 定时器推唱片和唱臂，不跟屏幕刷新率绑定（这块屏 240 Hz，
        // 用 on_next_frame 会每秒排 240 次整窗重绘）。
        // 暂停中：只在唱臂还没抬回位时补几帧，抬完就彻底静下来，不留任何常驻定时器。
        let arm_target = if is_playing { 1.0 } else { 0.0 };
        if is_playing {
            self.ensure_ticker(cx);
        } else if (self.arm - arm_target).abs() > 0.004 {
            cx.on_next_frame(window, |this, _window, cx| {
                if this.advance(cx) {
                    cx.notify();
                }
            });
        }

        let root = div()
            .id("now-playing")
            .key_context("now-playing")
            .track_focus(&self.focus_handle)
            .relative()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .bg(background)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let position_secs = {
                    let info = cx.global::<PlaybackInfo>().clone();
                    *info.position.read(cx) as f64 / 1000.0
                };
                let duration_secs = {
                    let info = cx.global::<PlaybackInfo>().clone();
                    *info.duration.read(cx) as f64 / 1000.0
                };

                match event.keystroke.key.as_str() {
                    "escape" => {
                        // 面板或者模式菜单开着时先收起它们，再退出播放页
                        if this.playlist_open {
                            this.playlist_open = false;
                        } else if this.mode_open {
                            this.mode_open = false;
                        } else {
                            this.visible.write(cx, false);
                        }
                        cx.notify();
                    }
                    // M 切换小窗，F 切换全屏
                    "m" => this.toggle_mini(window, cx),
                    "f" => window.toggle_fullscreen(),
                    // 空格播放/暂停
                    "space" => window.dispatch_action(Box::new(PlayPause), cx),
                    "left" => {
                        cx.global::<PlaybackInterface>()
                            .seek((position_secs - 5.0).max(0.0));
                    }
                    "right" => {
                        if duration_secs > 0.0 {
                            cx.global::<PlaybackInterface>()
                                .seek((position_secs + 5.0).min(duration_secs));
                        }
                    }
                    _ => {}
                }
            }))
            // 模式气泡、播放列表面板开着时，按到别处就收起来。
            // 按在气泡 / 面板里的那一下会被它们自己的 occlude 挡住，不会冒泡到这里；
            // 按在模式按钮、播放列表按钮上的那一下由它们自己 `stop_propagation` 截住。
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    let mut changed = false;
                    if this.mode_open {
                        this.mode_open = false;
                        changed = true;
                    }
                    if this.playlist_open {
                        this.playlist_open = false;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            // 背景层：大窗用封面缩略图拉满整窗（72px 的小图天然就是模糊的）再压暗色，小窗用纯色
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .size_full()
                    .when(!compact, |this| {
                        this.when_some(art_key, |this, key| {
                            this.child(
                                managed_image(("now-playing-bg", 0_usize), key)
                                    .thumb()
                                    .object_fit(ObjectFit::Fill)
                                    .size_full(),
                            )
                        })
                        .child(
                            div()
                                .absolute()
                                .top(px(0.0))
                                .left(px(0.0))
                                .size_full()
                                .bg(tint.backdrop),
                        )
                    }),
            )
            // 内容层
            .child(
                div()
                    .relative()
                    .w_full()
                    .h_full()
                    .flex()
                    .flex_col()
                    .px(px(pad_x))
                    .pt(px(head_top))
                    .pb(px(pad_y))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .h(px(head_h))
                            // 左上角箭头的占位：真正能点的那颗挂到 root 最后（见下），
                            // 这里只留出同样的宽度和边距，让 body 的起始位置保持不变
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(46.0))
                                    .h(px(head_h))
                                    .ml(px(-16.0)),
                            )
                            // 右边这条只负责把剩余的横向空间吃掉，让箭头贴在左边；
                            // 真正能拖的是下面铺满整条标题栏的 `now-playing-titlebar`
                            .child(div().flex_1().h_full().ml(px(6.0))),
                    )
                    .child(body)
                    .child(bottom),
            )
            // 最右侧的「播放列表」入口：常驻不隐藏，面板展开时往左让到面板边上，
            // 这样不用点空白也能把面板收起来
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .right(px(toggle_right))
                    .flex()
                    .items_center()
                    .when(show_toggle, |this| this.child(toggle)),
            )
            // 右上角窗口按钮：位置和尺寸跟主界面标题栏那三颗一模一样，
            // 从窗口内沿 6px 起、30×30、间距 3，关闭那颗正好压在角上。
            // 排在播放列表面板前面，面板滑出来时会把它们盖住，不会出现两个叉挨着。
            .child(
                div()
                    .absolute()
                    .top(px(head_top))
                    .right(px(head_top))
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .child(window_button(
                        "now-playing-fullscreen",
                        MAXIMIZE,
                        text,
                        win_hover,
                        win_active,
                        |_, window: &mut Window, _| {
                            window.toggle_fullscreen();
                        },
                    ))
                    .child(window_button(
                        "now-playing-mini",
                        MINIMIZE,
                        text,
                        win_hover,
                        win_active,
                        cx.listener(|this, _, window, cx| this.toggle_mini(window, cx)),
                    ))
                    .child(window_button(
                        "now-playing-close",
                        CROSS,
                        text,
                        close_hover,
                        close_active,
                        cx.listener(|this, _, _, cx| {
                            this.visible.write(cx, false);
                            cx.notify();
                        }),
                    )),
            )
            // 整条标题栏的拖拽区：从顶边下沿 `head_top` 铺到标题栏底边。
            // 顶上这 6px 故意留空，让给缩放把手：系统自己在最上面约 4px 回 HTTOP，
            // 剩下的由 `window_resize` 用客户端热区接住。要是从 0 铺满，
            // 顶部整条都会变成 HTCAPTION，上边和左上角就永远只能拖、不能缩。
            // 左边靠箭头自己的 occlude 让位，右边按「三颗 30px 按钮 + 两条 3px 间距 +
            // 内沿 6px」切掉 102px，别把窗口按钮的点击抢走。
            //
            // 这里**不再**按 `is_fullscreen()` 决定是否注册。全屏切换是异步的：从全屏
            // 退出来那一小段时间里 `Window::is_fullscreen()` 可能还是 true，整条拖拽区
            // 就不注册，表现就是「全屏缩小之后标题栏拖不动」。全屏时平台层的
            // `WM_NCHITTEST` 本来就直接返回 None，不会给出 HTCAPTION，所以无条件注册
            // 是安全的，只要在处理函数里判一次全屏就够了。
            .child(
                div()
                    .id("now-playing-titlebar")
                    .absolute()
                    .top(px(head_top))
                    .left(px(window_resize::GRAB))
                    .right(px(WIN_BUTTONS_RESERVE))
                    .h(px(head_h))
                    .window_control_area(WindowControlArea::Drag)
                    // 兜底：`WindowControlArea::Drag` 要经过 GPUI 的命中测试，
                    // 窗口刚还原、尺寸刚变的那几帧里矩形容易对不上，标题栏就拖不动。
                    // 这里在按下时再走一遍经典 Win32 移动循环，系统正常回 HTCAPTION
                    // 时这次按下根本到不了元素，不会重复触发。
                    .on_mouse_down(MouseButton::Left, move |ev, window, _| {
                        if ev.click_count == 2 {
                            return;
                        }
                        if window.is_fullscreen() {
                            return;
                        }
                        let grab = px(window_resize::GRAB);
                        if ev.position.x < grab || ev.position.y < grab {
                            return;
                        }
                        #[cfg(target_os = "windows")]
                        window_resize::start_window_move(window);
                        #[cfg(not(target_os = "windows"))]
                        window.start_window_move();
                    }),
            )
            .children(panel)
            // 左上角收起的细线箭头：无底、无描边，只有一个 V 形。
            // 必须排在标题栏拖拽区之后 —— 拖拽区是后绘制的，压在箭头上面会把
            // 按下事件当成拖窗口吞掉，箭头就点不动了
            .child(
                div()
                    .id("now-playing-collapse")
                    .absolute()
                    .top(px(head_top))
                    .left(px(pad_x - 16.0 + 8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(30.0))
                    .h(px(head_h))
                    .cursor_pointer()
                    .occlude()
                    .rounded(px(6.0))
                    .hover(|this| this.bg(tint.hover))
                    .child(
                        icon(CHEVRON_DOWN_THIN)
                            .size(px(30.0))
                            .flex_none()
                            .text_color(muted),
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        // 全屏时收起播放页要顺手退出全屏，
                        // 否则只关掉播放页，会留一个全屏的主界面在那儿。
                        // gpui 的 toggle_fullscreen 是异步派发的（下一轮事件循环才
                        // SetWindowPos 重建窗口、改窗口样式），所以先把手里的视图切
                        // 回主界面，再把退出全屏排到下一帧，别让同一次点击里
                        // 「重建窗口」和「切换视图」互相打断
                        let was_fullscreen = window.is_fullscreen();
                        this.visible.write(cx, false);
                        cx.notify();
                        if was_fullscreen {
                            cx.on_next_frame(window, |_, window, _| window.toggle_fullscreen());
                        }
                    })),
            )
            // 播放页没有 WindowChrome 外框，缩放把手自己挂
            .child(window_resize::handles());

        root
    }
}

/// 少量与主题无关的叠色：悬浮态、卡片底、边框、唱片标签描边。
/// 深浅主题各用一套，这样浅色主题下不会出现「白底上叠白」的隐形元素。
#[derive(Clone, Copy)]
struct Tint {
    backdrop: Rgba,
    hover: Rgba,
    close_hover: Rgba,
    card: Rgba,
    card_border: Rgba,
    label_border: Rgba,
    empty_art: Rgba,
    empty_art_icon: Rgba,
    /// 右侧播放列表面板的底色。
    panel: Rgba,
    /// 面板里「正在播放」那一行的高亮底。
    panel_current: Rgba,
    /// 唱臂接头（转轴那颗圆盘）的盘面。
    arm_joint: Rgba,
    /// 接头的外边缘描边。
    arm_joint_edge: Rgba,
    /// 接头里那圈细线。
    arm_joint_ring: Rgba,
    /// 接头下方的软阴影（画几层圆做渐隐）。
    arm_shadow: Rgba,
    /// 唱臂金属管。
    arm_tube: Rgba,
    /// 金属管上的一道高光。
    arm_tube_hi: Rgba,
    /// 顶上那截轴承帽的金属色（比臂管深一点，才分得出层）。
    arm_cap: Rgba,
    /// 拾音头。
    arm_head: Rgba,
    /// 接头后面那团浅色托（参照图里接头底下的白晕）。
    arm_halo: Rgba,
    /// 这套叠色是按浅色主题配的（唱片上色深浅要跟着主题反着走）。
    light: bool,
}

impl Tint {
    fn from_theme(theme: &Theme) -> Self {
        if theme.is_light() {
            Self {
                // 浅色：白色蒙版盖住封面缩略图，只留一点底色
                backdrop: rgba(0xf7f8faF2),
                hover: rgba(0x1f232910),
                // 关闭键：图标跟随 text 是深色字，压不住 Windows 那种饱和红，改用柔红
                close_hover: rgba(0xf6d4d2ff),
                card: rgba(0x1f23290A),
                card_border: rgba(0x1f23291C),
                label_border: rgba(0x1f232926),
                empty_art: theme.album_art_background,
                empty_art_icon: rgba(0x1f232940),
                panel: rgba(0xfbfcfdff),
                panel_current: rgba(0x00b96b14),
                // 浅色唱片臂：接头是一颗白盘，靠阴影和里圈细线跟底色分开
                arm_joint: rgba(0xfefeffff),
                arm_joint_edge: rgba(0x1f232912),
                arm_joint_ring: rgba(0x1f23291f),
                arm_shadow: rgba(0x2b3340ff),
                arm_tube: rgba(0xaab2bbff),
                arm_tube_hi: rgba(0xffffffe0),
                arm_cap: rgba(0x848d95ff),
                arm_head: rgba(0xf7f8faff),
                arm_halo: rgba(0xffffffcc),
                light: true,
            }
        } else {
            Self {
                backdrop: rgba(0x08080ce6),
                hover: rgba(0xffffff16),
                close_hover: rgba(0xc42b1cff),
                card: rgba(0xffffff07),
                card_border: rgba(0xffffff10),
                label_border: rgba(0xffffff26),
                empty_art: rgba(0x1a1a22ff),
                empty_art_icon: rgba(0xffffff44),
                panel: rgba(0x1b1b22f5),
                panel_current: rgba(0x00b96b1f),
                arm_joint: rgba(0x1c1c24ff),
                arm_joint_edge: rgba(0xffffff2b),
                arm_joint_ring: rgba(0xffffff1f),
                arm_shadow: rgba(0x000000ff),
                arm_tube: rgba(0x2b2b36ff),
                arm_tube_hi: rgba(0xd8dae3f2),
                arm_cap: rgba(0x50505cff),
                arm_head: rgba(0x2a2a33ff),
                arm_halo: rgba(0xffffff14),
                light: false,
            }
        }
    }
}

/// 最右侧那颗「播放列表」按钮：白底圆球，点开面板。
fn playlist_button(
    color: Rgba,
    tint: Tint,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id("now-playing-playlist-toggle")
        .size(px(46.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .bg(tint.panel)
        .border_1()
        .border_color(tint.card_border)
        .shadow_lg()
        .hover(move |style| style.bg(tint.hover))
        // 这一下是按按钮的，别让根节点抢先把面板收掉，不然 toggle 会看到反过来的状态
        .on_mouse_down(
            MouseButton::Left,
            |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation(),
        )
        .on_click(on_click)
        .child(icon(PLAYLIST).size(px(20.0)).text_color(color))
}

fn icon_button(
    id: &'static str,
    icon_name: &'static str,
    size_px: f32,
    color: Rgba,
    hover: Rgba,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(size_px))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_click(on_click)
        .child(icon(icon_name).size(px(size_px * 0.55)).text_color(color))
}

/// 标题栏窗口按钮：尺寸、间距、圆角、悬浮色都跟主界面 `WindowButton` 那一套对齐，
/// 这样从播放页退回主界面，右上角那几颗不会跳位。
fn window_button(
    id: &'static str,
    icon_name: &'static str,
    color: Rgba,
    hover: Rgba,
    active: Rgba,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .w(px(30.0))
        .h(px(30.0))
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .occlude()
        .hover(move |style| style.bg(hover))
        .active(move |style| style.bg(active))
        .on_click(on_click)
        .child(icon(icon_name).size(px(14.0)).text_color(color))
}

fn progress_row(
    position_ms: u64,
    duration_ms: u64,
    label_size: f32,
    muted: Rgba,
) -> impl IntoElement {
    let ratio = if duration_ms > 0 {
        (position_ms as f32 / duration_ms as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .w(px(44.0))
                .flex_shrink_0()
                .text_size(px(label_size))
                .text_color(muted)
                .child(format_duration(position_ms)),
        )
        .child(
            div().flex_1().min_w(px(0.0)).child(
                slider()
                    .w_full()
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .id("now-playing-progress")
                    .change_interval(Duration::from_millis(33))
                    .value(ratio)
                    .on_change(move |value, _, cx| {
                        if duration_ms > 0 {
                            cx.global::<PlaybackInterface>()
                                .seek(value as f64 * duration_ms as f64 / 1000.0);
                        }
                    }),
            ),
        )
        .child(
            div()
                .w(px(44.0))
                .flex_shrink_0()
                .text_size(px(label_size))
                .text_color(muted)
                .child(format_duration(duration_ms)),
        )
}

/// 播放页底部的播放模式：随机、顺序、单曲循环、列表循环。
/// 随机和循环在底层是两个开关，这里合成一个用户视角的模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PlayMode {
    Shuffle,
    Sequential,
    RepeatOne,
    RepeatAll,
}

impl PlayMode {
    fn of(shuffling: bool, repeating: RepeatState) -> Self {
        if shuffling {
            Self::Shuffle
        } else {
            match repeating {
                RepeatState::NotRepeating => Self::Sequential,
                RepeatState::RepeatingOne => Self::RepeatOne,
                RepeatState::Repeating => Self::RepeatAll,
            }
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Shuffle => SHUFFLE,
            Self::Sequential => REPEAT_SEQ,
            Self::RepeatOne => REPEAT_ONE_MARK,
            Self::RepeatAll => REPEAT,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Shuffle => "随机播放",
            Self::Sequential => "顺序播放",
            Self::RepeatOne => "单曲循环",
            Self::RepeatAll => "列表循环",
        }
    }

    fn shuffling(self) -> bool {
        matches!(self, Self::Shuffle)
    }

    fn repeating(self) -> RepeatState {
        match self {
            Self::Sequential => RepeatState::NotRepeating,
            Self::RepeatOne => RepeatState::RepeatingOne,
            // 随机播放按列表循环走，到底了接着随机下一轮
            Self::Shuffle | Self::RepeatAll => RepeatState::Repeating,
        }
    }
}

/// 气泡里的一行：图标 + 文字，整行可点，行与行之间由调用方插分隔线。
fn mode_menu_row(
    id: &'static str,
    icon_name: &'static str,
    label: &'static str,
    text: Rgba,
    hover: Rgba,
    on_down: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(14.0))
        .h(px(42.0))
        .px(px(18.0))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_mouse_down(MouseButton::Left, on_down)
        .child(icon(icon_name).size(px(19.0)).flex_none().text_color(text))
        .child(div().text_size(px(15.0)).text_color(text).child(label))
}

/// 气泡底下那个朝下的小尖角，用画布画个三角形，贴在卡片下沿中线。
fn mode_menu_tail(left: f32, width: f32, height: f32, color: Rgba) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let ox = bounds.origin.x.as_f32();
            let oy = bounds.origin.y.as_f32();
            let mut builder = PathBuilder::fill();
            builder.add_polygon(
                &[
                    point(px(ox), px(oy)),
                    point(px(ox + width), px(oy)),
                    point(px(ox + width * 0.5), px(oy + height)),
                ],
                true,
            );
            paint(window, builder.build().ok(), color);
        },
    )
    .absolute()
    .left(px(left))
    .bottom(px(-height))
    .w(px(width))
    .h(px(height))
    .flex_none()
}

/// 播放模式气泡：白卡片、四行、行间细分割线，底下一个朝向按钮的小尖角。
fn mode_menu(
    card_w: f32,
    text: Rgba,
    surface: Rgba,
    divider: Rgba,
    hover: Rgba,
    shuffle_pick: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    sequential_pick: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    repeat_one_pick: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    repeat_all_pick: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hairline = |this: Div| this.mx(px(0.0)).h(px(1.0)).w_full().flex_none().bg(divider);

    div()
        .id("np-mode-menu")
        // 气泡同样压在歌词栏上方，滚轮别穿到下面去
        .occlude()
        .relative()
        .w(px(card_w))
        .child(
            div()
                .w(px(card_w))
                .py(px(4.0))
                .flex()
                .flex_col()
                .bg(surface)
                .rounded(px(10.0))
                .shadow_md()
                .child(mode_menu_row(
                    "mode-random",
                    PlayMode::Shuffle.icon(),
                    PlayMode::Shuffle.label(),
                    text,
                    hover,
                    shuffle_pick,
                ))
                .child(hairline(div()))
                .child(mode_menu_row(
                    "mode-sequential",
                    PlayMode::Sequential.icon(),
                    PlayMode::Sequential.label(),
                    text,
                    hover,
                    sequential_pick,
                ))
                .child(hairline(div()))
                .child(mode_menu_row(
                    "mode-repeat-one",
                    PlayMode::RepeatOne.icon(),
                    PlayMode::RepeatOne.label(),
                    text,
                    hover,
                    repeat_one_pick,
                ))
                .child(hairline(div()))
                .child(mode_menu_row(
                    "mode-repeat-all",
                    PlayMode::RepeatAll.icon(),
                    PlayMode::RepeatAll.label(),
                    text,
                    hover,
                    repeat_all_pick,
                )),
        )
        .child(mode_menu_tail((card_w - 16.0) * 0.5, 16.0, 9.0, surface))
}

#[allow(clippy::too_many_arguments)]
fn transport_row(
    play_size: f32,
    is_playing: bool,
    mode_control: AnyElement,
    text: Rgba,
    background: Rgba,
    tint: Tint,
) -> impl IntoElement {
    let side = play_size * 0.74;

    div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(play_size * 0.42))
        .child(mode_control)
        .child(icon_button(
            "now-playing-prev",
            PREV_TRACK,
            side,
            text,
            tint.hover,
            |_, window, cx| {
                window.dispatch_action(Box::new(Previous), cx);
            },
        ))
        .child(
            div()
                .id("now-playing-play")
                .size(px(play_size))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .bg(text)
                .hover(|style| style.opacity(0.85))
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(PlayPause), cx);
                })
                .child(
                    icon(if is_playing { PAUSE } else { PLAY })
                        .size(px(play_size * 0.40))
                        .text_color(background),
                ),
        )
        .child(icon_button(
            "now-playing-next",
            NEXT_TRACK,
            side,
            text,
            tint.hover,
            |_, window, cx| {
                window.dispatch_action(Box::new(Next), cx);
            },
        ))
}

fn volume_control(
    volume: f64,
    prev_volume: f64,
    text: Rgba,
    muted: Rgba,
    tint: Tint,
) -> impl IntoElement {
    let muted_state = volume <= 0.0001;

    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(icon_button(
            "now-playing-volume",
            if muted_state { VOLUME_OFF } else { VOLUME },
            30.0,
            if muted_state { muted } else { text },
            tint.hover,
            move |_, _, cx| {
                let interface = cx.global::<PlaybackInterface>();
                if muted_state {
                    interface.set_volume(if prev_volume > 0.0 { prev_volume } else { 0.6 });
                } else {
                    interface.set_volume(0.0);
                }
            },
        ))
        .child(
            div().w(px(96.0)).child(
                slider()
                    .w_full()
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .id("now-playing-volume-slider")
                    .change_interval(Duration::from_millis(33))
                    .value(volume.clamp(0.0, 1.0) as f32)
                    .on_change(|value, _, cx| {
                        cx.global::<PlaybackInterface>().set_volume(value as f64);
                    }),
            ),
        )
}

fn cover_image(
    art_key: Option<ManagedImageKey>,
    size: f32,
    circle: bool,
    tint: Tint,
) -> AnyElement {
    match art_key {
        Some(key) => managed_image(("now-playing-cover", circle as usize), key)
            .object_fit(ObjectFit::Cover)
            .size_full()
            .when(circle, |this| this.rounded_full())
            .into_any_element(),
        None => div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(tint.empty_art)
            .child(
                icon(MUSIC)
                    .size(px(size * 0.4))
                    .text_color(tint.empty_art_icon),
            )
            .into_any_element(),
    }
}

/// 唱片机：一台横放的唱盘，封面几乎铺满盘面、跟着唱片一起转，唱臂按 `arm` 在 0（抬起）到 1（落针）之间摆动。
fn turntable(
    card_w: f32,
    card_h: f32,
    label_size: f32,
    art_key: Option<ManagedImageKey>,
    covers: Option<Arc<RenderImage>>,
    angle: f32,
    arm: f32,
    disc_tint: Option<Rgba>,
    tint: Tint,
) -> impl IntoElement {
    let label_left = card_w * RECORD_CX - label_size / 2.0;
    let label_top = card_h * RECORD_CY - label_size / 2.0;

    // 转过角度的图优先（这就是"转动的封面"），还没有转到角度的图时先贴原图顶着
    let face: Option<AnyElement> = if let Some(covers) = covers {
        Some(
            cover_frame(covers, 0)
                .size_full()
                .rounded_full()
                .into_any_element(),
        )
    } else {
        art_key.map(|key| {
            managed_image(("now-playing-label", 0_usize), key)
                .object_fit(ObjectFit::Cover)
                .size_full()
                .rounded_full()
                .into_any_element()
        })
    };
    let has_art = face.is_some();

    div()
        .relative()
        .flex_shrink_0()
        .w(px(card_w))
        .h(px(card_h))
        .rounded(px(card_h * 0.06))
        .bg(tint.card)
        .border_1()
        .border_color(tint.card_border)
        // 盘面：黑胶、纹路、跟着角度转的反光（颜色按封面主色走）
        .child(paint_layer(move |bounds, window| {
            paint_record(bounds, angle, disc_tint, tint, window)
        }))
        // 封面：占盘面九成，跟着唱片一起转
        .child(
            div()
                .absolute()
                .left(px(label_left))
                .top(px(label_top))
                .size(px(label_size))
                .rounded_full()
                .overflow_hidden()
                .border_1()
                .border_color(tint.label_border)
                .when(!has_art, |this| {
                    this.bg(tint.empty_art)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            icon(MUSIC)
                                .size(px(label_size * 0.24))
                                .text_color(tint.empty_art_icon),
                        )
                })
                .children(face),
        )
        // 唱臂永远盖在最上层
        .child(paint_layer(move |bounds, window| {
            paint_arm(bounds, arm, tint, window)
        }))
}

/// 一层透明的绘制画布，铺满父容器。
/// 注意：canvas 自己不带尺寸（`Style::default()` 会缩成 0），样式必须挂在 canvas 上。
fn paint_layer(paint: impl 'static + Fn(Bounds<Pixels>, &mut Window)) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint(bounds, window),
    )
    .absolute()
    .top(px(0.0))
    .left(px(0.0))
    .size_full()
}

/// 多帧位图里的某一帧。GPUI 自带的 `img` 固定画第 0 帧，只能自己画一层。
struct CoverFrame {
    image: Arc<RenderImage>,
    frame: usize,
    style: StyleRefinement,
}

fn cover_frame(image: Arc<RenderImage>, frame: usize) -> CoverFrame {
    CoverFrame {
        image,
        frame,
        style: StyleRefinement::default(),
    }
}

impl Styled for CoverFrame {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl IntoElement for CoverFrame {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CoverFrame {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.refine(&self.style);
        let layout_id = window.request_layout(style, [], cx);
        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        // 圆角按绘制区自己算（rounded_full 在这条自绘元素上不生效，直接给个半边长的一半）
        let radius = bounds.size.width.min(bounds.size.height) / 2.0;
        let corner_radii = Corners {
            top_left: radius,
            top_right: radius,
            bottom_right: radius,
            bottom_left: radius,
        };
        let _ = window.paint_image(
            bounds,
            bounds,
            corner_radii,
            self.image.clone(),
            self.frame,
            false,
        );
    }
}

fn paint_record(
    bounds: Bounds<Pixels>,
    angle: f32,
    accent: Option<Rgba>,
    tint: Tint,
    window: &mut Window,
) {
    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let cx = ox + w * RECORD_CX;
    let cy = oy + h * RECORD_CY;
    let r = h * RECORD_R;
    let label_r = r * LABEL_RATIO;

    // 盘体、纹路、标签外圈三层的色：有封面主色就按主色调，没有就退回原来的黑胶
    let (body, groove, ring, rim, sweep) = match accent {
        Some(a) if tint.light => (
            mix_color(a, COLOR_WHITE, 0.66),
            mix_color(a, COLOR_WHITE, 0.46),
            mix_color(a, COLOR_BLACK, 0.60),
            mix_color(a, COLOR_WHITE, 0.22),
            Rgba {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.40,
            },
        ),
        Some(a) => (
            mix_color(a, COLOR_BLACK, 0.72),
            mix_color(a, COLOR_BLACK, 0.56),
            mix_color(a, COLOR_WHITE, 0.26),
            mix_color(a, COLOR_WHITE, 0.42),
            Rgba {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.16,
            },
        ),
        None if tint.light => (
            rgba(0x14161bff),
            rgba(0x22242bff),
            rgba(0xffffff2e),
            rgba(0xffffff30),
            rgba(0xffffff2e),
        ),
        None => (
            rgba(0x0b0b10ff),
            rgba(0x14141bff),
            rgba(0xffffff26),
            rgba(0xffffff24),
            rgba(0xffffff26),
        ),
    };

    // 盘底一圈淡影，浅色盘放浅色卡片上才有厚度
    if tint.light {
        for i in 1..=3 {
            let color = Rgba {
                r: 0.42,
                g: 0.46,
                b: 0.44,
                a: 0.12 - 0.032 * i as f32,
            };
            paint(
                window,
                circle_fill(cx, cy + h * 0.006, r + h * 0.010 * i as f32, 96),
                color,
            );
        }
    }
    // 盘体
    paint(window, circle_fill(cx, cy, r, 96), body);
    // 外沿：先压一圈深一点的边，把盘子的轮廓勾出来（浅色盘放白底上不勾就糊住了）
    paint(window, circle_stroke(cx, cy, r, 96, h * 0.0085), rim);
    // 边里侧一道细高光
    paint(
        window,
        circle_stroke(cx, cy, r - h * 0.0042, 96, h * 0.0022),
        mix_color(body, COLOR_WHITE, 0.45),
    );
    // 一圈一圈的沟槽纹：从标签外沿一直排到盘边
    for i in 0..8 {
        let k = 0.735 + 0.034 * i as f32;
        let radius = r * k;
        if radius <= label_r * 1.06 {
            continue;
        }
        paint(window, circle_stroke(cx, cy, radius, 96, 0.9), groove);
    }
    // 标签外沿那圈深色环
    paint(
        window,
        circle_stroke(cx, cy, label_r * 1.035, 96, h * 0.011),
        ring,
    );

    let base = angle.to_radians();

    // 旋转反光：一段长弧，对面一段明显更短更淡的弧。
    // 两段等长的对称弧每转 180° 就长得一模一样，盘面看起来会比封面快一倍；
    // 长短不一样之后盘面要转满一圈才复现，视觉周期就和封面帧（一圈 360°）对齐了。
    for (offset, span, fade) in [
        (0.0_f32, 0.72_f32, 1.0_f32),
        (std::f32::consts::PI, 0.30, 0.55),
    ] {
        let start = base + offset;
        let color = Rgba {
            r: sweep.r,
            g: sweep.g,
            b: sweep.b,
            a: sweep.a * fade,
        };
        let mut builder = PathBuilder::stroke(px(h * 0.008));
        for step in 0..=14 {
            let a = start + span * step as f32 / 14.0;
            let p = point(px(cx + r * 0.955 * a.cos()), px(cy + r * 0.955 * a.sin()));
            if step == 0 {
                builder.move_to(p);
            } else {
                builder.line_to(p);
            }
        }
        paint(window, builder.build().ok(), color);
    }
}

/// 唱臂的落针几何：把唱臂摆成与唱片外沿相切。
/// 相切的含义就是这个接触点上，臂身正好顺着唱片转动的切线方向——看起来像针在沟里走。
/// 返回（臂长（按卡片高度 h 计），落针角度（度，屏幕坐标系，y 向下））。
fn arm_geometry() -> (f32, f32) {
    let cx = RECORD_CX * DECK_RATIO;
    let cy = RECORD_CY;
    let px = PIVOT_X * DECK_RATIO;
    let py = PIVOT_Y;

    let dx = cx - px;
    let dy = cy - py;
    let d = (dx * dx + dy * dy).sqrt();
    // 直角三角形的另一条边：转轴到切点的长度
    let len = (d * d - RECORD_R * RECORD_R).max(0.0).sqrt();

    let beta = dy.atan2(dx);
    let alpha = (len / d).clamp(-1.0, 1.0).acos();
    let play_deg = (beta - alpha).to_degrees();

    // 切点再顺半径往盘心收一截：针落在外沿里侧的沟槽上，而不是刚好蹭着盘边
    let rad = play_deg.to_radians();
    let tx = px + len * rad.cos();
    let ty = py + len * rad.sin();
    let vx = tx - cx;
    let vy = ty - cy;
    let v = (vx * vx + vy * vy).sqrt().max(1e-4);
    let land = RECORD_R * LAND_RATIO;
    let lx = cx + vx / v * land - px;
    let ly = cy + vy / v * land - py;

    ((lx * lx + ly * ly).sqrt(), ly.atan2(lx).to_degrees())
}

/// 一根两端带半圆的「胶囊」轮廓，用来画帽子和唱头。
fn capsule(a: (f32, f32), b: (f32, f32), r: f32, segments: usize) -> Vec<Point<Pixels>> {
    let ang = (b.1 - a.1).atan2(b.0 - a.0);
    let mut pts = Vec::with_capacity(segments * 2 + 2);
    for i in 0..=segments {
        let t =
            ang + std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / segments as f32;
        pts.push(point(px(a.0 + r * t.cos()), px(a.1 + r * t.sin())));
    }
    for i in 0..=segments {
        let t =
            ang - std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / segments as f32;
        pts.push(point(px(b.0 + r * t.cos()), px(b.1 + r * t.sin())));
    }
    pts
}

fn paint_arm(bounds: Bounds<Pixels>, arm: f32, tint: Tint, window: &mut Window) {
    let ox = bounds.origin.x.as_f32();
    let oy = bounds.origin.y.as_f32();
    let w = bounds.size.width.as_f32();
    let h = bounds.size.height.as_f32();
    let (len_ratio, play_deg) = arm_geometry();
    let len = h * len_ratio;

    let pivot_x = ox + w * PIVOT_X;
    let pivot_y = oy + h * PIVOT_Y;
    // arm: 0 = 抬开，1 = 落针
    let theta = (play_deg - ARM_LIFT_DEG * (1.0 - arm.clamp(0.0, 1.0))).to_radians();
    let (dx, dy) = (theta.cos(), theta.sin());
    let tip_x = pivot_x + len * dx;
    let tip_y = pivot_y + len * dy;

    let base_r = h * 0.040;
    let (nx, ny) = (-dy, dx);

    // 接头背后那团浅色托：三层由大到小叠出来，边就软了
    let halo = tint.arm_halo;
    for (scale, k) in [(1.95f32, 0.10f32), (1.65, 0.16), (1.38, 0.26)] {
        let color = Rgba {
            r: halo.r,
            g: halo.g,
            b: halo.b,
            a: halo.a * k,
        };
        paint(
            window,
            circle_fill(pivot_x, pivot_y, base_r * scale, 56),
            color,
        );
    }

    // 顶上的轴承帽：顺臂身往回，帽根一直扎进接头里，帽头露在外面
    let collar_len = h * 0.070;
    let collar_r = h * 0.0125;
    let collar_tip = (pivot_x - dx * collar_len, pivot_y - dy * collar_len);

    // 金属管：从顶帽那端整根穿到针尖，中间一段会被接头和唱头压住
    let mut builder = PathBuilder::stroke(px(h * 0.0135));
    builder.move_to(point(px(collar_tip.0), px(collar_tip.1)));
    builder.line_to(point(px(tip_x), px(tip_y)));
    paint(window, builder.build().ok(), tint.arm_tube);
    // 管壁偏一侧的高光，杆子才看着是圆的
    let ho = h * 0.0036;
    let mut builder = PathBuilder::stroke(px(h * 0.0042));
    builder.move_to(point(
        px(collar_tip.0 - nx * ho),
        px(collar_tip.1 - ny * ho),
    ));
    builder.line_to(point(px(tip_x - nx * ho), px(tip_y - ny * ho)));
    paint(window, builder.build().ok(), tint.arm_tube_hi);

    // 顶帽：接头往上伸出去的一截金属圆柱，上面两道亮环
    let collar_in = (
        pivot_x - dx * (collar_len - h * 0.052),
        pivot_y - dy * (collar_len - h * 0.052),
    );
    let mut builder = PathBuilder::fill();
    builder.add_polygon(&capsule(collar_tip, collar_in, collar_r, 14), true);
    paint(window, builder.build().ok(), tint.arm_cap);
    let mut builder = PathBuilder::stroke(px(h * 0.0018));
    builder.add_polygon(&capsule(collar_tip, collar_in, collar_r, 14), true);
    paint(window, builder.build().ok(), tint.arm_joint_edge);
    for k in [0.20f32, 0.44] {
        let p = (
            collar_tip.0 + (collar_in.0 - collar_tip.0) * k,
            collar_tip.1 + (collar_in.1 - collar_tip.1) * k,
        );
        let mut builder = PathBuilder::stroke(px(h * 0.0026));
        builder.move_to(point(px(p.0 - nx * collar_r), px(p.1 - ny * collar_r)));
        builder.line_to(point(px(p.0 + nx * collar_r), px(p.1 + ny * collar_r)));
        paint(window, builder.build().ok(), tint.arm_tube_hi);
    }

    // 接头：三层由大到小的淡圆当软阴影，再盖上那颗白盘
    let sh = tint.arm_shadow;
    for i in 1..=3 {
        let a = sh.a * (0.34 - 0.08 * i as f32);
        let color = Rgba {
            r: sh.r,
            g: sh.g,
            b: sh.b,
            a,
        };
        paint(
            window,
            circle_fill(
                pivot_x + h * 0.005,
                pivot_y + h * 0.010,
                base_r * (1.0 + 0.055 * i as f32),
                48,
            ),
            color,
        );
    }
    paint(
        window,
        circle_fill(pivot_x, pivot_y, base_r, 48),
        tint.arm_joint,
    );
    paint(
        window,
        circle_stroke(pivot_x, pivot_y, base_r, 48, h * 0.0022),
        tint.arm_joint_edge,
    );
    // 接头里那圈细线
    paint(
        window,
        circle_stroke(pivot_x, pivot_y, base_r * 0.62, 48, h * 0.0028),
        tint.arm_joint_ring,
    );

    // 唱头：白色胶囊，顺着臂身躺在盘沿上
    let head_len = h * 0.058;
    let head_w = h * 0.027;
    let head_a = (tip_x - dx * head_len, tip_y - dy * head_len);
    let head_b = (tip_x - dx * h * 0.004, tip_y - dy * h * 0.004);
    let mut builder = PathBuilder::fill();
    builder.add_polygon(&capsule(head_a, head_b, head_w / 2.0, 14), true);
    paint(window, builder.build().ok(), tint.arm_head);
    let mut builder = PathBuilder::stroke(px(h * 0.0018));
    builder.add_polygon(&capsule(head_a, head_b, head_w / 2.0, 14), true);
    paint(window, builder.build().ok(), tint.arm_joint_edge);
}

fn paint(window: &mut Window, path: Option<Path<Pixels>>, color: Rgba) {
    if let Some(path) = path {
        window.paint_path(path, color);
    }
}

fn circle_fill(cx: f32, cy: f32, r: f32, segments: usize) -> Option<Path<Pixels>> {
    let mut builder = PathBuilder::fill();
    builder.add_polygon(&polygon(cx, cy, r, segments), true);
    builder.build().ok()
}

fn circle_stroke(cx: f32, cy: f32, r: f32, segments: usize, width: f32) -> Option<Path<Pixels>> {
    let mut builder = PathBuilder::stroke(px(width));
    builder.add_polygon(&polygon(cx, cy, r, segments), true);
    builder.build().ok()
}

fn polygon(cx: f32, cy: f32, r: f32, segments: usize) -> Vec<Point<Pixels>> {
    (0..segments)
        .map(|i| {
            let a = i as f32 / segments as f32 * std::f32::consts::TAU;
            point(px(cx + r * a.cos()), px(cy + r * a.sin()))
        })
        .collect()
}

fn format_duration(ms: u64) -> String {
    let total_seconds = ms / 1000;
    format!("{:02}:{:02}", total_seconds / 60, total_seconds % 60)
}

/// 把封面按 `angle` 转到 `out` 里，输出是 `size×size` 的方图（BGRx，和 GPUI 位图同序）。
/// 只取原图中间那块正方形（圆里正好看全），出界的地方留黑，外面由圆角裁掉。
fn rotate_cover(src: &CoverSource, size: u32, angle: f32, out: &mut Vec<u8>) {
    let n = size as usize;
    out.clear();
    out.resize(n * n * 4, 0);

    let rad = angle.to_radians();
    let (sin, cos) = (rad.sin(), rad.cos());
    let half = size as f32 / 2.0;
    let farthest = half - 0.5;
    let farthest2 = farthest * farthest;
    // 边缘只有最后 1.2 像素需要开方压 alpha，其余像素跳过这个开销
    let soft2 = (farthest - 1.2) * (farthest - 1.2);
    let scale = src.side / size as f32;
    let center_x = src.left + src.side / 2.0;
    let center_y = src.top + src.side / 2.0;
    let max_x = src.width as usize - 1;
    let max_y = src.height as usize - 1;
    let stride = src.width as usize * 4;
    let row = n * 4;
    let offset = 0.5 - half;
    // 每往右一个像素，反算回去的坐标就平移一个固定步长，行内连加即可
    let step_x = cos * scale;
    let step_y = -sin * scale;

    for y in 0..n {
        let dy = y as f32 + 0.5 - half;
        let dy2 = dy * dy;
        let mut sx = center_x + (offset * cos + dy * sin) * scale - 0.5;
        let mut sy = center_y + (offset * -sin + dy * cos) * scale - 0.5;
        let base = y * row;

        for x in 0..n {
            let dx = x as f32 + offset;
            let dist2 = dx * dx + dy2;
            let cur_x = sx;
            let cur_y = sy;
            sx += step_x;
            sy += step_y;

            // 圆外的像素反正是透明的（外面被圆角裁掉），先判半径直接跳过，省下四个角的活
            if dist2 > farthest2 {
                continue;
            }
            // 目标像素反着转回原图坐标
            if cur_x < 0.0 || cur_y < 0.0 || cur_x >= src.width || cur_y >= src.height {
                continue;
            }

            let fx = cur_x.floor();
            let fy = cur_y.floor();
            // 双线性权重按 8 位定点算，比浮点快不少
            let tx = ((cur_x - fx) * 256.0) as u32;
            let ty = ((cur_y - fy) * 256.0) as u32;
            let x0 = fx as usize;
            let y0 = fy as usize;
            let x1 = (x0 + 1).min(max_x);
            let y1 = (y0 + 1).min(max_y);

            let i00 = y0 * stride + x0 * 4;
            let i10 = y0 * stride + x1 * 4;
            let i01 = y1 * stride + x0 * 4;
            let i11 = y1 * stride + x1 * 4;
            let o = base + x * 4;

            // 四个角的权重先乘好，每个通道只剩 4 次乘法
            let w00 = (256 - tx) * (256 - ty);
            let w10 = tx * (256 - ty);
            let w01 = (256 - tx) * ty;
            let w11 = tx * ty;

            // 索引都已在上面校验过、x1/y1 也夹在界内，省掉 16 次越界检查
            unsafe {
                for c in 0..4 {
                    let a = u32::from(*src.pixels.get_unchecked(i00 + c));
                    let b = u32::from(*src.pixels.get_unchecked(i10 + c));
                    let d = u32::from(*src.pixels.get_unchecked(i01 + c));
                    let e = u32::from(*src.pixels.get_unchecked(i11 + c));
                    *out.get_unchecked_mut(o + c) =
                        ((a * w00 + b * w10 + d * w01 + e * w11) >> 16) as u8;
                }

                // 圆边上最后 1 像素渡一下，圆看起来才不生硬
                // （GPUI 的位图按「色×alpha」预乘存，所以四路一起乘，只压 alpha 会出白角）
                if dist2 > soft2 {
                    let cover = ((farthest - dist2.sqrt()) / 1.2).clamp(0.0, 1.0);
                    if cover < 1.0 {
                        for c in 0..4 {
                            let v = *out.get_unchecked(o + c);
                            *out.get_unchecked_mut(o + c) = (f32::from(v) * cover) as u8;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod cover_frame_tests {
    use super::{COVER_FRAME_COUNT, frame_index};

    const LEN: usize = COVER_FRAME_COUNT as usize;

    #[test]
    fn zero_angle_picks_first_frame() {
        assert_eq!(frame_index(0.0, LEN), 0);
    }

    #[test]
    fn rounds_to_the_nearest_frame() {
        // 步长 2.4°：1° 还不到半帧，1.3° 已经过半帧
        assert_eq!(frame_index(1.0, LEN), 0);
        assert_eq!(frame_index(1.3, LEN), 1);
        assert_eq!(frame_index(5.0, LEN), 2);
    }

    #[test]
    fn a_full_turn_lands_back_on_the_first_frame() {
        assert_eq!(frame_index(360.0, LEN), 0);
        assert_eq!(frame_index(360.0 * 3.0 + 1.0, LEN), 0);
    }

    #[test]
    fn negative_angles_wrap_forward() {
        // -1° 等于 359°，离整圈只差 1°，四舍五入回到第 0 帧
        assert_eq!(frame_index(-1.0, LEN), 0);
        // -2° 等于 358°，落在最后一帧
        assert_eq!(frame_index(-2.0, LEN), LEN - 1);
    }

    #[test]
    fn empty_frame_list_does_not_panic() {
        assert_eq!(frame_index(123.0, 0), 0);
    }

    #[test]
    fn every_angle_stays_inside_the_table() {
        let mut angle = 0.0f32;
        while angle < 720.0 {
            assert!(frame_index(angle, LEN) < LEN, "angle {angle} out of range");
            angle += 0.37;
        }
    }
}
