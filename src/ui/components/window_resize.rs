//! 无边框窗口的拖拽缩放。
//!
//! Windows 后端只在隐藏标题栏时给「上边缘」做了 `WM_NCHITTEST` 命中测试，右边缘 / 下边缘 /
//! 右下角只剩系统给的 1px，实际根本抓不住。`Window::start_window_resize` 在 Windows 后端里也
//! 是空实现，所以这里自己接。
//!
//! 实现方式是**按下那一刻就把这次拖拽整体交给系统**：`ReleaseCapture` 之后给窗口发一条
//! `WM_NCLBUTTONDOWN` + `HTLEFT` / `HTRIGHT` / `HTBOTTOM` / `HTBOTTOMLEFT` / `HTBOTTOMRIGHT`，
//! 由 `DefWindowProc` 进入 Windows 自己的缩放循环。
//!
//! 为什么不用「自己逐帧 `Window::resize`」那套：鼠标事件只对下一帧有效，得靠画布每帧重新注册
//! 监听来续命，一旦某一帧没重绘监听就断了；更致命的是拖右边缘时鼠标很快就跑到窗口外面，
//! 客户端再也收不到 `MouseMove`，窗口就跟不上手，表现出来就是「边缘拖不动」。系统自己的循环
//! 用 `SetCapture` 抓住鼠标，出窗口也照样跟手，尺寸也严格等于鼠标位移，不会因为叠加逻辑自己
//! 变大变小。
//!
//! 另一条硬规矩是**顶部标题栏那一条只拖不缩**：标题栏左右两端离窗口边也才几个像素，
//! 如果把左右边缘的 6px 抓取带一路铺到顶，用户从标题栏靠边的地方按下去会变成改宽度，
//! 看着就是「拖窗口的时候窗口自己在变形」。所以左右抓取带在标题栏高度内一律不生效，
//! 顶部 6px 则留给系统 `HTTOP` 和 `window_resize` 的客户端热区。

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

/// 贴着窗口边缘多宽算缩放把手。
pub const GRAB: f32 = 6.0;

/// 顶部标题栏区高度。这一段里的左右边缘不当缩放把手，整条都归拖动。
pub const TITLE_ZONE: f32 = 36.0;

/// 宽度占到屏幕这个比例以上，才认为 `IsZoomed` 反映的是真最大化。
const MAXIMIZED_WIDTH_RATIO: f32 = 0.8;

/// 贴着窗口左边 / 右边 / 下边的三条缩放热区。
///
/// 用三条独立的元素热区，而不是窗口级 `on_mouse_event`：那种监听只对「下一帧」有效，
/// 每帧渲染时得重新注册一次，页面静止（没有唱片旋转、没有动画）时根本等不到下一帧，
/// 把手就整体失效了 —— 主界面边缘拖不动就是这么来的。元素热区走的是元素命中，
/// 只要光标落在上面就必定触发，跟有没有重绘无关。
///
/// 三条热区的上下左右都刻意错开，不重叠：
/// * 左边那条从标题栏下沿铺到底（含左下角，按下时按 y 判角）
/// * 右边那条同样铺到底（含右下角）
/// * 下边那条左右各让出 `GRAB`，只负责中间那一段
///
/// 顶部不铺：上面 6px 归系统 `HTTOP` 和 `window_resize` 的客户端判定，
/// 标题栏高度内又整条归拖动，见 `TITLE_ZONE`。
pub fn handles() -> impl IntoElement {
    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .size_full()
        .child(
            div()
                .id("resize-left-zone")
                .absolute()
                .top(px(TITLE_ZONE))
                .left(px(0.0))
                .bottom(px(GRAB))
                .w(px(GRAB))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    if !can_resize(window, cx) {
                        return;
                    }
                    start_resize(ResizeKind::Left, window);
                }),
        )
        .child(
            div()
                .id("resize-right-zone")
                .absolute()
                .top(px(TITLE_ZONE))
                .right(px(0.0))
                .bottom(px(GRAB))
                .w(px(GRAB))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    if !can_resize(window, cx) {
                        return;
                    }
                    start_resize(ResizeKind::Right, window);
                }),
        )
        .child(
            div()
                .id("resize-bottom-zone")
                .absolute()
                .left(px(GRAB))
                .right(px(GRAB))
                .bottom(px(0.0))
                .h(px(GRAB))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    if !can_resize(window, cx) {
                        return;
                    }
                    start_resize(ResizeKind::Bottom, window);
                }),
        )
        // 两个角单独成块，压在三条边上面：角上按下必定是「带角的缩放」，
        // 不必再从按下坐标反推自己是不是落在角上，少一层可能算错的判断。
        .child(
            div()
                .id("resize-bottom-left-zone")
                .absolute()
                .left(px(0.0))
                .bottom(px(0.0))
                .w(px(GRAB))
                .h(px(GRAB))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    if !can_resize(window, cx) {
                        return;
                    }
                    start_resize(ResizeKind::BottomLeft, window);
                }),
        )
        .child(
            div()
                .id("resize-bottom-right-zone")
                .absolute()
                .right(px(0.0))
                .bottom(px(0.0))
                .w(px(GRAB))
                .h(px(GRAB))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    if !can_resize(window, cx) {
                        return;
                    }
                    start_resize(ResizeKind::BottomRight, window);
                }),
        )
}

/// 这个窗口现在能不能被缩放。
fn can_resize(window: &Window, cx: &App) -> bool {
    !window.is_fullscreen() && !looks_genuinely_maximized(window, cx)
}

/// 把这次按下交给系统自己的缩放循环。
fn start_resize(kind: ResizeKind, window: &Window) {
    #[cfg(windows)]
    start_system_resize(kind, window);
    #[cfg(not(windows))]
    let _ = (kind, window);
}

/// 鼠标落在这个位置上该拖哪条边 / 哪个角。
///
/// 运行时用的是 `handles()` 里三条独立热区，不靠这个函数；这里保留完整的坐标判定，
/// 一是三条热区按下判角（左下 / 右下）用的是同一套规则，二是单测可以拿它把
/// 「标题栏两端不算缩放」「顶部让给系统」这些边界钉死。
#[cfg_attr(not(test), allow(dead_code))]
fn edge_at(position: Point<Pixels>, window_size: Size<Pixels>) -> Option<ResizeKind> {
    let grab = px(GRAB);
    let in_title_zone = position.y < px(TITLE_ZONE);
    let left = position.x < grab && !in_title_zone;
    let right = position.x > window_size.width - grab && !in_title_zone;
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
    use windows::Win32::UI::WindowsAndMessaging::HTCAPTION;

    send_nc_button(window, HTCAPTION);
}

/// 自己发起边缘缩放，交给系统自己的缩放循环。
#[cfg(windows)]
fn start_system_resize(kind: ResizeKind, window: &Window) {
    send_nc_button(window, kind.native_code());
}

#[cfg(windows)]
fn send_nc_button(window: &Window, code: u32) {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        UI::{
            Input::KeyboardAndMouse::ReleaseCapture,
            WindowsAndMessaging::{GetCursorPos, PostMessageW, WM_NCLBUTTONDOWN},
        },
    };

    let Some(hwnd) = hwnd_of(window) else {
        return;
    };

    // 一定要带真实的光标屏幕坐标：`DefWindowProc` 拿它当这次拖拽的起点，
    // 传 0 等于告诉系统「鼠标在 (0,0) 按下」，带角的缩放会算错方向。
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
    }
    let lparam = ((point.y as isize) << 16) | ((point.x as isize) & 0xFFFF);

    unsafe {
        // 系统只认「鼠标已按下 + 非客户区」这一对状态，先把自己这边的捕获放掉。
        let _ = ReleaseCapture();
        // 这里必须用 `PostMessage` 而不是 `SendMessage`：我们此刻正在 GPUI 的
        // `WM_LBUTTONDOWN` 处理栈里，同步发出去的话，系统的移动 / 缩放循环会在
        // 我们返回之前跑起来，返回后 GPUI 再 `SetCapture` 一下就把捕获抢回去，
        // 系统循环当场失效 —— 表现时好时坏，同一个位置有时能拖有时拖不动。
        // 投递到消息队列里排队，等这次按下分发彻底结束、系统再接管就稳了。
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut c_void)),
            WM_NCLBUTTONDOWN,
            WPARAM(code as usize),
            LPARAM(lparam),
        );
    }
}

#[cfg(windows)]
impl ResizeKind {
    /// 对应的非客户区命中码，直接喂给 `WM_NCLBUTTONDOWN`。
    fn native_code(self) -> u32 {
        use windows::Win32::UI::WindowsAndMessaging::{
            HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTLEFT, HTRIGHT,
        };

        match self {
            Self::Right => HTRIGHT,
            Self::Bottom => HTBOTTOM,
            Self::BottomRight => HTBOTTOMRIGHT,
            Self::Left => HTLEFT,
            Self::BottomLeft => HTBOTTOMLEFT,
        }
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
use std::ffi::c_void;

#[cfg(test)]
mod tests {
    // 这里不能用 `use super::*;`：那会把文件顶部的 `use gpui::*;` 一起带进来，
    // gpui 也导出了一个叫 `test` 的属性宏，会把内建的 `#[test]` 顶掉，
    // 结果就是 `recursion limit reached while expanding #[test]`。
    use gpui::{point, px, size};

    use super::{ResizeKind, edge_at, is_real_maximized};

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
        assert_eq!(probe(1.0, 1.0), None);
        assert_eq!(probe(799.0, 1.0), None);
    }

    #[test]
    fn title_bar_ends_are_drag_not_resize() {
        // 标题栏高度内，贴着左右两端也是拖动区：这里按下去应该是挪窗口，
        // 不能变成改宽度，否则「拖标题栏」看起来像窗口在自己变形
        assert_eq!(probe(1.0, 20.0), None);
        assert_eq!(probe(799.0, 20.0), None);
        assert_eq!(probe(1.0, 35.0), None);
        // 刚过标题栏下沿，左右抓取带立刻恢复
        assert_eq!(probe(1.0, 37.0), Some(ResizeKind::Left));
        assert_eq!(probe(799.0, 37.0), Some(ResizeKind::Right));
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

    #[test]
    fn minimum_size_window_still_has_handles() {
        // 迷你页 360×560 正好是最小尺寸，四条边都得能抓
        let mini = size(px(360.0), px(560.0));

        assert_eq!(
            edge_at(point(px(1.0), px(300.0)), mini),
            Some(ResizeKind::Left)
        );
        assert_eq!(
            edge_at(point(px(359.0), px(300.0)), mini),
            Some(ResizeKind::Right)
        );
        assert_eq!(
            edge_at(point(px(180.0), px(559.0)), mini),
            Some(ResizeKind::Bottom)
        );
    }
}
