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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeKind {
    Right,
    Bottom,
    BottomRight,
    Top,
    Left,
    TopLeft,
    TopRight,
    BottomLeft,
}

impl ResizeKind {
    /// 哪些方向需要同时移动窗口原点。
    fn moves_origin(self) -> bool {
        matches!(
            self,
            Self::Top | Self::Left | Self::TopLeft | Self::TopRight | Self::BottomLeft
        )
    }

    /// 带左边的不复用 `Window::resize`，其余交给它。
    fn from_edge(edge: ResizeEdge) -> Option<Self> {
        match edge {
            ResizeEdge::Right => Some(Self::Right),
            ResizeEdge::Bottom => Some(Self::Bottom),
            ResizeEdge::BottomRight => Some(Self::BottomRight),
            #[cfg(windows)]
            ResizeEdge::Top => Some(Self::Top),
            #[cfg(windows)]
            ResizeEdge::Left => Some(Self::Left),
            #[cfg(windows)]
            ResizeEdge::TopLeft => Some(Self::TopLeft),
            #[cfg(windows)]
            ResizeEdge::TopRight => Some(Self::TopRight),
            #[cfg(windows)]
            ResizeEdge::BottomLeft => Some(Self::BottomLeft),
            // 非 Windows 后端没有设置窗口位置的 API，带左/上的方向按原样留空
            #[cfg(not(windows))]
            _ => None,
        }
    }

    fn cursor(self) -> CursorStyle {
        match self {
            Self::Right | Self::Left => CursorStyle::ResizeLeftRight,
            Self::Bottom | Self::Top => CursorStyle::ResizeUpDown,
            Self::BottomRight | Self::TopLeft => CursorStyle::ResizeUpLeftDownRight,
            Self::TopRight | Self::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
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

#[derive(Default)]
struct ResizeState {
    active: Option<Active>,
}

impl Global for ResizeState {}

/// 窗口最小尺寸，和 `WindowOptions::window_min_size` 保持一致。
const MIN_WIDTH: f32 = 360.0;
const MIN_HEIGHT: f32 = 420.0;

/// 贴着窗口边缘多宽算缩放把手。
pub const GRAB: f32 = 6.0;

pub fn start(kind: ResizeKind, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    // 最大化的窗口在 Windows 上改尺寸会被当成「最小化」，直接忽略
    if window.is_maximized() {
        return;
    }

    #[cfg(windows)]
    let (rect, cursor) = {
        let hwnd = hwnd_of(window);
        let rect = hwnd.and_then(window_rect).unwrap_or_default();
        let cursor = cursor_pos().unwrap_or_default();
        (rect, cursor)
    };

    cx.set_global(ResizeState {
        active: Some(Active {
            kind,
            last: position,
            size: window.bounds().size,
            #[cfg(windows)]
            rect,
            #[cfg(windows)]
            cursor,
        }),
    });
    window.refresh();
}

pub fn start_edge(edge: ResizeEdge, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    if let Some(kind) = ResizeKind::from_edge(edge) {
        start(kind, position, window, cx);
    }
}

fn is_active(cx: &App) -> bool {
    cx.try_global::<ResizeState>()
        .map(|state| state.active.is_some())
        .unwrap_or(false)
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
            if let Some(kind) = edge_at(window.mouse_position(), window_size) {
                window.set_window_cursor_style(kind.cursor());
            }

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

                cx.set_global(ResizeState {
                    active: Some(active),
                });
            });

            window.on_mouse_event(|_: &MouseUpEvent, _phase, window, cx| {
                if is_active(cx) {
                    cx.set_global(ResizeState::default());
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
fn edge_at(position: Point<Pixels>, window_size: Size<Pixels>) -> Option<ResizeKind> {
    let grab = px(GRAB);
    let left = position.x < grab;
    let right = position.x > window_size.width - grab;
    let top = position.y < grab;
    let bottom = position.y > window_size.height - grab;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeKind::TopLeft),
        (_, true, true, _) => Some(ResizeKind::TopRight),
        (true, _, _, true) => Some(ResizeKind::BottomLeft),
        (_, true, _, true) => Some(ResizeKind::BottomRight),
        (_, true, _, _) => Some(ResizeKind::Right),
        (_, _, _, true) => Some(ResizeKind::Bottom),
        (true, _, _, _) => Some(ResizeKind::Left),
        (_, _, true, _) => Some(ResizeKind::Top),
        _ => None,
    }
}

/// 最大化的窗口还原成普通大小。
///
/// Windows 后端只有 `zoom_window`（最大化），没有反向操作，这里直接给系统发 `SW_RESTORE`。
pub fn restore_window(window: &Window) {
    #[cfg(windows)]
    {
        if let Some(hwnd) = hwnd_of(window) {
            use windows::Win32::{
                Foundation::HWND,
                UI::WindowsAndMessaging::{SW_RESTORE, ShowWindowAsync},
            };

            unsafe {
                let _ = ShowWindowAsync(HWND(hwnd as *mut c_void), SW_RESTORE);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = window;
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
    active.cursor = (cursor_x, cursor_y);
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
    let (mut left, mut top, mut right, mut bottom) = rect;

    if matches!(
        kind,
        ResizeKind::Left | ResizeKind::TopLeft | ResizeKind::BottomLeft
    ) {
        left = (left + dx).min(right - min_w);
    }
    if matches!(kind, ResizeKind::Right | ResizeKind::TopRight) {
        right = (right + dx).max(left + min_w);
    }
    if matches!(
        kind,
        ResizeKind::Top | ResizeKind::TopLeft | ResizeKind::TopRight
    ) {
        top = (top + dy).min(bottom - min_h);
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

    use super::{ResizeKind, edge_at};

    #[cfg(windows)]
    use super::resized_rect;

    fn probe(x: f32, y: f32) -> Option<ResizeKind> {
        edge_at(point(px(x), px(y)), size(px(800.0), px(600.0)))
    }

    #[test]
    fn corners_win_over_edges() {
        assert_eq!(probe(1.0, 1.0), Some(ResizeKind::TopLeft));
        assert_eq!(probe(799.0, 1.0), Some(ResizeKind::TopRight));
        assert_eq!(probe(1.0, 599.0), Some(ResizeKind::BottomLeft));
        assert_eq!(probe(799.0, 599.0), Some(ResizeKind::BottomRight));
    }

    #[test]
    fn each_side_grabs_away_from_corners() {
        assert_eq!(probe(400.0, 1.0), Some(ResizeKind::Top));
        assert_eq!(probe(400.0, 599.0), Some(ResizeKind::Bottom));
        assert_eq!(probe(1.0, 300.0), Some(ResizeKind::Left));
        assert_eq!(probe(799.0, 300.0), Some(ResizeKind::Right));
    }

    #[test]
    fn body_and_far_inside_are_not_handles() {
        assert_eq!(probe(400.0, 300.0), None);
        // 刚好越过 6px 抓取带
        assert_eq!(probe(7.0, 7.0), None);
        assert_eq!(probe(793.0, 593.0), None);
    }

    #[cfg(windows)]
    #[test]
    fn resizing_left_and_top_moves_the_origin() {
        let rect = (100, 100, 900, 700);
        // 左边往右拖 20、上边往下拖 10：只动左上，右下不动
        assert_eq!(
            resized_rect(ResizeKind::Left, rect, 20, 0, 360, 420),
            (120, 100, 900, 700)
        );
        assert_eq!(
            resized_rect(ResizeKind::Top, rect, 0, 10, 360, 420),
            (100, 110, 900, 700)
        );
        // 左上角：两个方向一起动
        assert_eq!(
            resized_rect(ResizeKind::TopLeft, rect, 20, 10, 360, 420),
            (120, 110, 900, 700)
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
        assert_eq!(
            resized_rect(ResizeKind::TopRight, rect, 40, 10, 360, 420),
            (100, 110, 940, 700)
        );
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
        // 上边同理：高度夹在 420，下边不动
        assert_eq!(
            resized_rect(ResizeKind::Top, rect, 0, 900, 360, 420),
            (100, 280, 900, 700)
        );
    }
}
