use gpui::{prelude::FluentBuilder, *};
use smallvec::SmallVec;

use crate::ui::{
    components::{
        icons::{CROSS, MAXIMIZE, MINIMIZE, MINUS, icon},
        window_resize,
    },
    constants::APP_ROUNDING,
    theme::Theme,
};

#[derive(IntoElement)]
pub struct WindowHeader {
    left: SmallVec<[AnyElement; 2]>,
    right: SmallVec<[AnyElement; 2]>,
    div: Div,
    main_window: bool,
}

impl WindowHeader {
    pub fn new() -> Self {
        Self {
            left: SmallVec::new(),
            right: SmallVec::new(),
            div: div(),
            main_window: false,
        }
    }

    pub fn left(mut self, element: impl IntoElement) -> Self {
        self.left.push(element.into_any_element());
        self
    }

    pub fn right(mut self, element: impl IntoElement) -> Self {
        self.right.push(element.into_any_element());
        self
    }

    pub fn main_window(mut self, main_window: bool) -> Self {
        self.main_window = main_window;
        self
    }
}

impl Styled for WindowHeader {
    fn style(&mut self) -> &mut StyleRefinement {
        self.div.style()
    }
}

impl RenderOnce for WindowHeader {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let decorations = window.window_decorations();
        let theme = cx.global::<Theme>();

        let left_container = div()
            .pl(px(12.0))
            .pb(px(8.0))
            .pt(px(7.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(self.left);

        let right_container = div()
            .ml_auto()
            .flex()
            .items_center()
            .gap(px(8.0))
            .children(self.right);

        self.div
            .flex()
            .items_center()
            .w_full()
            .text_sm()
            .min_h(px(30.0))
            .max_h(px(30.0))
            .id("titlebar")
            .border_color(theme.border_color)
            .window_control_area(WindowControlArea::Drag)
            // 拖动兜底：平时由上面的 Drag 区让系统在 WM_NCHITTEST 里回 HTCAPTION，
            // 这条链要经过 GPUI 的命中测试，窗口从最大化还原、矩形刚变的那几帧对不上，
            // 标题栏就会拖不动（或者变成在改窗口大小）。这里再挂一条按下的兜底，
            // 只有系统没把这次按下当成 HTCAPTION 时才会走到，直接走 Win32 的移动循环。
            .on_mouse_down(MouseButton::Left, move |ev, window, _| {
                if ev.click_count == 2 {
                    return;
                }

                // 四周 6px 是 `window_resize` 的缩放把手。那里按下时缩放已经启动了，
                // 这里再补一次移动就成了「一边挪窗口一边改大小」，最明显的表现就是
                // 拖标题栏时窗口自己在变大变小。所以边缘四个方向一律让给缩放。
                let grab = px(window_resize::GRAB);
                let size = window.bounds().size;
                if ev.position.x < grab
                    || ev.position.y < grab
                    || ev.position.x > size.width - grab
                    || ev.position.y > size.height - grab
                {
                    return;
                }

                #[cfg(target_os = "windows")]
                window_resize::start_window_move(window);
                #[cfg(not(target_os = "windows"))]
                window.start_window_move();
            })
            .on_click(|ev, window, _| {
                if ev.click_count() == 2 {
                    if window.is_maximized() {
                        #[cfg(target_os = "windows")]
                        window_resize::restore_window(window);
                        #[cfg(not(target_os = "windows"))]
                        let _ = window;
                    } else {
                        window.zoom_window();
                    }
                }
            })
            .map(|div| match decorations {
                Decorations::Server => div,
                Decorations::Client { tiling } => div
                    .when(!(tiling.top || tiling.left), |div| {
                        div.rounded_tl(APP_ROUNDING)
                    })
                    .when(!(tiling.top || tiling.right), |div| {
                        div.rounded_tr(APP_ROUNDING)
                    }),
            })
            .when(cfg!(target_os = "macos"), |this| {
                this.child(div().w(px(72.0)))
            })
            .child(left_container)
            .child(right_container)
            .when(cfg!(not(target_os = "macos")), |this| {
                this.child(
                    div()
                        .flex()
                        .ml(px(6.0))
                        .gap(px(3.0))
                        .items_center()
                        .child(WindowButton::Minimize)
                        .child(WindowButton::Maximize)
                        .child(WindowButton::Close(self.main_window)),
                )
            })
    }
}

pub fn header() -> WindowHeader {
    WindowHeader::new()
}

#[derive(PartialEq, Clone, Copy, IntoElement)]
pub enum WindowButton {
    Close(bool),
    Minimize,
    Maximize,
}

impl RenderOnce for WindowButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.global::<Theme>();

        let (bg, hover, active) = if matches!(self, WindowButton::Close(_)) {
            (
                theme.close_button,
                theme.close_button_hover,
                theme.close_button_active,
            )
        } else {
            (
                theme.window_button,
                theme.window_button_hover,
                theme.window_button_active,
            )
        };

        div()
            .flex()
            .w(px(30.0))
            .h(px(30.0))
            .items_center()
            .justify_center()
            .cursor_pointer()
            .id(match self {
                WindowButton::Close(_) => "close",
                WindowButton::Minimize => "minimize",
                WindowButton::Maximize => "maximize",
            })
            .bg(bg)
            .hover(|this| this.bg(hover))
            .active(|this| this.bg(active))
            // Windows 上「最大化」这颗不给系统当窗口控制区用，交给下面的自绘点击：
            // 系统最大化只铺到工作区，任务栏那条永远空着，看起来就是没撑满屏幕
            .map(|div| match (self, cfg!(target_os = "windows")) {
                (WindowButton::Maximize, true) => div,
                (WindowButton::Close(_), _) => div.window_control_area(WindowControlArea::Close),
                (WindowButton::Minimize, _) => div.window_control_area(WindowControlArea::Min),
                (WindowButton::Maximize, false) => div.window_control_area(WindowControlArea::Max),
            })
            .text_size(px(12.0))
            .occlude()
            .child(
                icon(match self {
                    WindowButton::Close(_) => CROSS,
                    WindowButton::Minimize => MINUS,
                    WindowButton::Maximize => {
                        if window.is_maximized() || window.is_fullscreen() {
                            MINIMIZE
                        } else {
                            MAXIMIZE
                        }
                    }
                })
                .size(px(14.0)),
            )
            .rounded(px(4.0))
            .on_click(move |_, window, cx| match self {
                WindowButton::Close(false) => window.remove_window(),
                WindowButton::Close(true) => cx.quit(),
                WindowButton::Minimize => {
                    if !cfg!(target_os = "windows") {
                        window.minimize_window()
                    }
                }
                WindowButton::Maximize => {
                    // 走系统原生最大化 / 还原，和启动时 `main_window_bounds` 的
                    // `WindowBounds::Maximized` 保持同一套语义。拿无边框全屏模拟最大化会让
                    // 窗口丢掉 `WS_CAPTION` 等样式，`handle_hit_test_msg` 直接返回 `None`，
                    // 系统一个 `HTCAPTION` / 缩放热区都不给，标题栏拖不动、边缘也缩不了。
                    if window.is_fullscreen() {
                        window.toggle_fullscreen();
                    } else if window.is_maximized() {
                        #[cfg(target_os = "windows")]
                        window_resize::restore_window(window);
                        #[cfg(not(target_os = "windows"))]
                        window.zoom_window();
                    } else {
                        window.zoom_window();
                    }
                }
            })
    }
}
