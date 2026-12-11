//! 无边框窗口的拖拽缩放。
//!
//! Windows 后端只在隐藏标题栏时给「上边缘」做了 `WM_NCHITTEST` 命中测试，右边缘 / 下边缘 /
//! 右下角只剩系统给的 1px，实际根本抓不住。`Window::start_window_resize` 在 Windows 后端里也
//! 是空实现，所以这里自己实现。
//!
//! 右、下、右下可以不动窗口位置，累加位移调 `Window::resize` 就行。
//!
//! 左、上、以及带左/上的三个角必须同时挪动窗口位置，GPUI 没有这个 API，所以直接用
//! 屏幕坐标算目标矩形，交给 `SetWindowPos`。三条注意：
//!
//! * 位置用「按下时的窗口矩形 + 相对按下点的屏幕位移」算，不用每帧 `GetWindowRect`：
//!   `SetWindowPos` 是投给窗口线程异步生效的，读到的是滞后一帧的矩形，累加会抖。
//! * `SetWindowPos` 从别的工作线程发，不塞在 UI 线程的鼠标回调里，避免 WM_SIZE 在
//!   输入分发中途重入。
//! * 最小尺寸自己 clamp，走 `SetWindowPos` 绕过了系统的 `MINMAXINFO`。

#[cfg(windows)]
use std::ffi::c_void;

use gpui::*;

/// 可以拖的边和角。
///
/// 没有「上边」这一族：Windows 后端在 `WM_NCHITTEST` 里已经按系统边框厚度给了
/// `HTTOP` / `HTTOPLEFT` / `HTTOPRIGHT`，自己再接一遍只会和标题栏拖动区重叠。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeKind {
    Right,
    Bottom,
    BottomRight,
    Left,
    BottomLeft,
}

impl ResizeKind {
    /// 哪些方向需要同时移动窗口原点。
    fn moves_origin(self) -> bool {
        matches!(self, Self::Left | Self::BottomLeft)
    }

    fn cursor(self) -> CursorStyle {
        match self {
            Self::Right | Self::Left => CursorStyle::ResizeLeftRight,
            Self::Bottom => CursorStyle::ResizeUpDown,
            Self::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            Self::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
        }
    }
}

#[derive(Clone, Copy)]
struct Active {
    kind: ResizeKind,
    /// 上一帧的鼠标位置（窗口内逻辑坐标），给右边 / 下边累加用。
    last: Point<Pixels>,
    /// 上一帧的窗口尺寸，给右边 / 下边累加用。
    size: Size<Pixels>,
    /// 按下那一刻的窗口物理矩形 `(left, top, right, bottom)`，给带左上的方向用。
    #[cfg(windows)]
    rect: (i32, i32, i32, i32),
    /// 按下那一刻的屏幕光标物理坐标，给带左上的方向用。
    #[cfg(windows)]
    cursor: (i32, i32),
}

#[derive(Default, Clone)]
struct ResizeState {
    active: Option<Active>,
}

impl Global for ResizeState {}

/// 读改写全局状态。`set_global` 是整体替换，直接构造新值会把别的字段一起丢掉。
fn update(cx: &mut App, f: impl FnOnce(&mut ResizeState)) {
    let mut state = cx.try_global::<ResizeState>().cloned().unwrap_or_default();
    f(&mut state);
    cx.set_global(state);
}

/// 窗口最小尺寸，和 `WindowOptions::window_min_size` 保持一致。
const MIN_WIDTH: f32 = 360.0;
const MIN_HEIGHT: f32 = 420.0;

/// 贴着窗口边缘多宽算缩放把手。
pub const GRAB: f32 = 6.0;

/// 宽度占到屏幕这个比例以上，才认为 `IsZoomed` 反映的是真最大化。
const MAXIMIZED_WIDTH_RATIO: f32 = 0.8;

pub fn start(kind: ResizeKind, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    // 最大化的窗口在 Windows 上改尺寸会被当成「最小化」，直接忽略。
    // 全屏也要挡：Windows 后端的 `is_maximized()` 是 `!is_fullscreen() && IsZoomed(hwnd)`，
    // 全屏时它恒为 false，不单独判断的话全屏态下拖边缘照样能改大小。
    if window.is_fullscreen() || looks_genuinely_maximized(window, cx) {
        return;
    }

    #[cfg(windows)]
    let (rect, cursor) = {
        let hwnd = hwnd_of(window);
        let rect = hwnd.and_then(window_rect).unwrap_or_default();
        let cursor = cursor_pos().unwrap_or_default();
        (rect, cursor)
    };

    update(cx, |state| {
        state.active = Some(Active {
            kind,
            last: position,
            size: window.bounds().size,
            #[cfg(windows)]
            rect,
            #[cfg(windows)]
            cursor,
        });
    });
    window.refresh();
}

fn is_active(cx: &App) -> bool {
    cx.try_global::<ResizeState>()
        .map(|state| state.active.is_some())
        .unwrap_or(false)
}

/// 窗口是不是真的最大化。
///
/// 不能只看 `Window::is_maximized()`：`IsZoomed` 是和 `WS_MAXIMIZE` 样式绑的，和实际尺寸
/// 可能脱节。从最大化状态直接 `resize` 到迷你尺寸（360×560）时会留下「尺寸很小但
/// `IsZoomed` 仍为真」的假最大化，那种窗口必须还能拖边缘改大小，不能一挡了之。
/// 所以再比一下宽度：接近屏幕宽度才算真最大化。
fn looks_genuinely_maximized(window: &Window, cx: &App) -> bool {
    let width = window.bounds().size.width.as_f32();
    let screen_width = window
        .display(cx)
        .map(|display| display.visible_bounds().size.width.as_f32())
        .unwrap_or(width);
    is_real_maximized(window.is_maximized(), width, screen_width)
}

/// 判据本体：`IsZoomed` 为真，且窗口宽度确实铺到了屏幕宽度。
fn is_real_maximized(zoomed: bool, width: f32, screen_width: f32) -> bool {
    if !zoomed || screen_width <= 0.0 {
        return false;
    }
    width >= screen_width * MAXIMIZED_WIDTH_RATIO
}

/// 贴在窗口四边 / 四角的缩放区。
///
/// 用窗口级鼠标监听而不是元素 hitbox：页面里任何一层全屏容器都可能挡在把手前面，
/// 走窗口级监听只按坐标判断，稳得多。
pub fn handles() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |_, _, window, _cx| {
            let window_size = window.bounds().size;
            if !window.is_fullscreen()
                && let Some(kind) = edge_at(window.mouse_position(), window_size)
            {
                window.set_window_cursor_style(kind.cursor());
            }

            // 这些监听只对「下一帧」有效，渲染完就被 `WindowFrameState::clear` 清掉。
            // 所以必须每帧重新注册，不能按窗口去重 —— 之前为了防重复加过一次去重，
            // 结果第一帧之后监听全没了，边缘缩放整体失效。
            window.on_mouse_event(|event: &MouseDownEvent, _phase, window, cx| {
                if event.button != MouseButton::Left {
                    return;
                }
                let window_size = window.bounds().size;
                if let Some(kind) = edge_at(event.position, window_size) {
                    start(kind, event.position, window, cx);
                }
            });

            window.on_mouse_event(|event: &MouseMoveEvent, _phase, window, cx| {
                let Some(mut active) = cx.try_global::<ResizeState>().and_then(|s| s.active) else {
                    return;
                };

                // 缩放必须左键一直按着。系统自己进移动 / 缩放循环时、窗口被最小化再恢复时，
                // 这里都可能漏掉 MouseUp，`active` 就残留下来了，之后随便动一下鼠标窗口
                // 就跟着改大小。鼠标已经不按了，这次缩放直接作废。
                if event.pressed_button != Some(MouseButton::Left) {
                    update(cx, |state| state.active = None);
                    window.refresh();
                    return;
                }

                if active.kind.moves_origin() {
                    #[cfg(windows)]
                    move_origin_resize(&mut active, window);
                    #[cfg(not(windows))]
                    let _ = &mut active;
                } else {
                    let dx = event.position.x.as_f32() - active.last.x.as_f32();
                    let dy = event.position.y.as_f32() - active.last.y.as_f32();
                    if dx.abs() < 0.5 && dy.abs() < 0.5 {
                        return;
                    }

                    let mut width = active.size.width.as_f32();
                    let mut height = active.size.height.as_f32();
                    if matches!(active.kind, ResizeKind::Right | ResizeKind::BottomRight) {
                        width += dx;
                    }
                    if matches!(active.kind, ResizeKind::Bottom | ResizeKind::BottomRight) {
                        height += dy;
                    }

                    let next = size(px(width.max(MIN_WIDTH)), px(height.max(MIN_HEIGHT)));
                    window.resize(next);

                    active.last = event.position;
                    active.size = next;
                }

                update(cx, |state| state.active = Some(active));
            });

            window.on_mouse_event(|_: &MouseUpEvent, _phase, window, cx| {
                if is_active(cx) {
                    update(cx, |state| state.active = None);
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .top(px(0.0))
    .left(px(0.0))
    .size_full()
}

/// 鼠标落在这个位置上该拖哪条边 / 哪个角。
///
/// 顶部这条故意不返回：Windows 后端在 `WM_NCHITTEST` 里已经按系统边框厚度
/// （`frame_y`，通常 4~8px）回了 `HTTOP` / `HTTOPLEFT` / `HTTOPRIGHT`，自己再抢一遍
/// 只会跟自绘标题栏的拖动区重叠 —— 抓标题栏上部就变成在改高度，也就是「拖窗口时
/// 窗口大小也跟着变」。左边、右边、下边系统只留了 1px，必须自己接。
fn edge_at(position: Point<Pixels>, window_size: Size<Pixels>) -> Option<ResizeKind> {
    let grab = px(GRAB);
    let left = position.x < grab;
    let right = position.x > window_size.width - grab;
    let bottom = position.y > window_size.height - grab;
    match (left, right, bottom) {
        (true, _, true) => Some(ResizeKind::BottomLeft),
        (_, true, true) => Some(ResizeKind::BottomRight),
        (true, _, _) => Some(ResizeKind::Left),
        (_, true, _) => Some(ResizeKind::Right),
        (_, _, true) => Some(ResizeKind::Bottom),
        _ => None,
    }
}

/// 最大化的窗口还原成普通大小。
///
/// Windows 后端只有 `zoom_window`（最大化），没有反向操作，这里直接给系统发 `SW_RESTORE`。
/// 用同步的 `ShowWindow` 而不是 `ShowWindowAsync`：异步那条要等窗口线程下一轮消息才真正
/// 还原，这中间 GPUI 的 `rendered_frame` / `mouse_hit_test` 还是最大化那套矩形，标题栏的
/// 命中测试对不上新窗口，会有一段时间拖不动。同步返回之后再 `refresh` 一帧，让布局和
/// 命中测试立刻按新矩形重算。
pub fn restore_window(window: &mut Window) {
    #[cfg(windows)]
    {
        if let Some(hwnd) = hwnd_of(window) {
            use windows::Win32::{
                Foundation::HWND,
                UI::WindowsAndMessaging::{SW_RESTORE, ShowWindow},
            };

            unsafe {
                let _ = ShowWindow(HWND(hwnd as *mut c_void), SW_RESTORE);
            }
            window.refresh();
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// 自己发起标题栏拖动。
///
/// Windows 后端的 `Window::start_window_move` 是空实现，平时只能靠
/// `WindowControlArea::Drag` 让系统在 `WM_NCHITTEST` 里返回 `HTCAPTION`。但那条链要经过
/// GPUI 自己的命中测试，窗口从最大化还原、尺寸刚变的那几帧里容易对不上，标题栏就拖不动。
/// 这里走经典 Win32 路径：`ReleaseCapture` 之后给窗口发一条 `WM_NCLBUTTONDOWN` + `HTCAPTION`，
/// 由系统进入自己的移动循环，跟窗口当前是最大化还是还原无关。
#[cfg(windows)]
pub fn start_window_move(window: &Window) {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Input::KeyboardAndMouse::ReleaseCapture,
            WindowsAndMessaging::{HTCAPTION, SendMessageW, WM_NCLBUTTONDOWN},
        },
    };

    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    unsafe {
        let _ = ReleaseCapture();
        SendMessageW(
            HWND(hwnd as *mut c_void),
            WM_NCLBUTTONDOWN,
            Some(WPARAM(HTCAPTION as usize)),
            Some(LPARAM(0)),
        );
    }
}

#[cfg(windows)]
fn hwnd_of(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

#[cfg(windows)]
fn cursor_pos() -> Option<(i32, i32)> {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point).ok()? };
    Some((point.x, point.y))
}

#[cfg(windows)]
fn window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::{
        Foundation::{HWND, RECT},
        UI::WindowsAndMessaging::GetWindowRect,
    };

    let mut rect = RECT::default();
    unsafe { GetWindowRect(HWND(hwnd as *mut c_void), &mut rect).ok()? };
    Some((rect.left, rect.top, rect.right, rect.bottom))
}

/// 算好新矩形后丢给缩放线程。同一次拖动里排在队尾的旧目标会被丢掉，只应用最新的那个，
/// 不然拖快了窗口会追不上鼠标。
#[cfg(windows)]
fn apply_rect(hwnd: isize, rect: (i32, i32, i32, i32)) {
    use std::sync::{OnceLock, mpsc};
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos},
    };

    static SINK: OnceLock<mpsc::Sender<(isize, i32, i32, i32, i32)>> = OnceLock::new();
    let sink = SINK.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(isize, i32, i32, i32, i32)>();
        std::thread::Builder::new()
            .name("hummingbird-window-resize".to_string())
            .spawn(move || {
                while let Ok(mut cmd) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        cmd = newer;
                    }
                    let (hwnd, left, top, right, bottom) = cmd;
                    unsafe {
                        SetWindowPos(
                            HWND(hwnd as *mut c_void),
                            None,
                            left,
                            top,
                            right - left,
                            bottom - top,
                            SWP_NOZORDER | SWP_NOACTIVATE,
                        )
                        .ok();
                    }
                }
            })
            .expect("spawn window resize thread");
        tx
    });

    let (left, top, right, bottom) = rect;
    let _ = sink.send((hwnd, left, top, right, bottom));
}

#[cfg(windows)]
fn move_origin_resize(active: &mut Active, window: &Window) {
    let Some(hwnd) = hwnd_of(window) else {
        return;
    };
    let Some((cursor_x, cursor_y)) = cursor_pos() else {
        return;
    };

    // 相对「按下那一刻」的总位移，不能改成逐帧增量：`resized_rect` 始终拿按下时的
    // 原始矩形去算，如果这里把 `cursor` 更新成当前位置，下一次算的就只剩单步位移，
    // 窗口只会动第一步，然后钉在原地（实测左边缘拖 140px 只移动了 11px）。
    let dx = cursor_x - active.cursor.0;
    let dy = cursor_y - active.cursor.1;
    if dx == 0 && dy == 0 {
        return;
    }

    let scale = window.scale_factor();
    let min_w = (MIN_WIDTH * scale).round() as i32;
    let min_h = (MIN_HEIGHT * scale).round() as i32;

    let next = resized_rect(active.kind, active.rect, dx, dy, min_w, min_h);

    // 位置 / 尺寸都没变（比如已经顶到最小尺寸还在继续拖），不往线程里塞无效帧
    if next != active.rect {
        apply_rect(hwnd, next);
    }
}

/// 按鼠标位移算新窗口矩形，并把最小尺寸夹住。
///
/// 抽成纯函数是为了能单测：真落地只有 `SetWindowPos` 那一步，
/// 而夹最小尺寸的边界最容易写错（拖过头时光移动不变形，看着像卡住）。
#[cfg(windows)]
fn resized_rect(
    kind: ResizeKind,
    rect: (i32, i32, i32, i32),
    dx: i32,
    dy: i32,
    min_w: i32,
    min_h: i32,
) -> (i32, i32, i32, i32) {
    let (mut left, top, mut right, mut bottom) = rect;

    if matches!(kind, ResizeKind::Left | ResizeKind::BottomLeft) {
        left = (left + dx).min(right - min_w);
    }
    if matches!(kind, ResizeKind::Right) {
        right = (right + dx).max(left + min_w);
    }
    if matches!(kind, ResizeKind::BottomLeft) {
        bottom = (bottom + dy).max(top + min_h);
    }

    (left, top, right, bottom)
}

#[cfg(test)]
mod tests {
    // 这里不能用 `use super::*;`：那会把文件顶部的 `use gpui::*;` 一起带进来，
    // gpui 也导出了一个叫 `test` 的属性宏，会把内建的 `#[test]` 顶掉，
    // 结果就是 `recursion limit reached while expanding #[test]`。
    use gpui::{point, px, size};

    use super::{ResizeKind, edge_at, is_real_maximized};

    #[cfg(windows)]
    use super::resized_rect;

    fn probe(x: f32, y: f32) -> Option<ResizeKind> {
        edge_at(point(px(x), px(y)), size(px(800.0), px(600.0)))
    }

    #[test]
    fn bottom_corners_win_over_edges() {
        assert_eq!(probe(1.0, 599.0), Some(ResizeKind::BottomLeft));
        assert_eq!(probe(799.0, 599.0), Some(ResizeKind::BottomRight));
    }

    #[test]
    fn each_side_grabs_away_from_corners() {
        assert_eq!(probe(400.0, 599.0), Some(ResizeKind::Bottom));
        assert_eq!(probe(1.0, 300.0), Some(ResizeKind::Left));
        assert_eq!(probe(799.0, 300.0), Some(ResizeKind::Right));
    }

    #[test]
    fn top_edge_is_left_to_the_system() {
        // 顶部交给系统 `WM_NCHITTEST` 的 `HTTOP`，自己再接会和标题栏拖动区重叠
        assert_eq!(probe(400.0, 1.0), None);
        // 左上 / 右上只剩左边、右边这一维
        assert_eq!(probe(1.0, 1.0), Some(ResizeKind::Left));
        assert_eq!(probe(799.0, 1.0), Some(ResizeKind::Right));
    }

    #[test]
    fn body_and_far_inside_are_not_handles() {
        assert_eq!(probe(400.0, 300.0), None);
        // 刚好越过 6px 抓取带
        assert_eq!(probe(7.0, 7.0), None);
        assert_eq!(probe(793.0, 593.0), None);
    }

    #[test]
    fn a_zoomed_flag_on_a_small_window_is_not_a_real_maximize() {
        // 从最大化直接缩到迷你尺寸时 `WS_MAXIMIZE` 会留下来，
        // 这种「360×560 的假最大化」不能挡缩放，否则窄窗口四条边全抓不住
        assert!(!is_real_maximized(true, 360.0, 1920.0));
        assert!(!is_real_maximized(true, 1000.0, 1920.0));
        // 真最大化：铺满屏幕
        assert!(is_real_maximized(true, 1920.0, 1920.0));
        assert!(is_real_maximized(true, 1700.0, 1920.0));
        // 没 zoomed 时不论多大都不算最大化
        assert!(!is_real_maximized(false, 1920.0, 1920.0));
        // 拿不到屏幕宽度时保守放行，别把缩放全挡死
        assert!(!is_real_maximized(true, 800.0, 0.0));
    }

    #[cfg(windows)]
    #[test]
    fn resizing_left_moves_the_origin() {
        let rect = (100, 100, 900, 700);
        // 左边往右拖 20：只动左边，右边界不动
        assert_eq!(
            resized_rect(ResizeKind::Left, rect, 20, 0, 360, 420),
            (120, 100, 900, 700)
        );
    }

    #[cfg(windows)]
    #[test]
    fn resizing_right_edges_keeps_the_origin() {
        let rect = (100, 100, 900, 700);
        assert_eq!(
            resized_rect(ResizeKind::Right, rect, 40, 0, 360, 420),
            (100, 100, 940, 700)
        );
        // 左下角：左边和下边一起动
        assert_eq!(
            resized_rect(ResizeKind::BottomLeft, rect, 40, 30, 360, 420),
            (140, 100, 900, 730)
        );
    }

    #[cfg(windows)]
    #[test]
    fn minimum_size_clamps_instead_of_flipping() {
        // 800×600 的窗口往右拖 -700：宽度只能到 360，左边不动
        let rect = (100, 100, 900, 700);
        assert_eq!(
            resized_rect(ResizeKind::Left, rect, 700, 0, 360, 420),
            (540, 100, 900, 700)
        );
        // 再往右多拖，宽度不再变、左边也不再动
        assert_eq!(
            resized_rect(ResizeKind::Left, rect, 900, 0, 360, 420),
            (540, 100, 900, 700)
        );
    }
}
