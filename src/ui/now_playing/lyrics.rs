//! 播放页右侧（小窗为下方）的歌词区。
//!
//! 复用项目自带的 LRC 解析与歌词读取（`crate::ui::lyrics`），当前行高亮 + 平滑跟随滚动 +
//! 点击任意一行跳转到该时间点。数据链路与侧边栏歌词面板一致，只是外观按播放页重做。

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::*;

use crate::{
    playback::interface::PlaybackInterface,
    settings::SettingsGlobal,
    ui::{
        app::Pool,
        components::{
            async_resource::AsyncResource,
            icons::{MICROPHONE, icon},
            scrollbar::ScrollableHandle,
        },
        lyrics::{LyricsData, load_lyrics_data},
        models::PlaybackInfo,
        scroll_follow::SmoothScrollFollow,
        theme::Theme,
    },
};

const FOLLOW_ANIMATION_DURATION: Duration = Duration::from_millis(220);
const USER_INTERACTION_TIMEOUT: Duration = Duration::from_secs(3);
const COMPACT_THRESHOLD: f32 = 560.0;

pub(crate) struct NowPlayingLyrics {
    lyrics: Entity<AsyncResource<Option<PathBuf>, LyricsData>>,
    last_active_line: Option<usize>,
    scroll_handle: ScrollHandle,
    follow_pending: bool,
    follow_frame_scheduled: bool,
    scroll_follow: SmoothScrollFollow,
    last_user_interaction_at: Option<Instant>,
}

impl NowPlayingLyrics {
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            let playback_info = cx.global::<PlaybackInfo>().clone();
            let current_track = playback_info.current_track.clone();
            let position = playback_info.position.clone();

            let initial_path = current_track
                .read(cx)
                .as_ref()
                .map(|track| track.get_path().to_path_buf());
            let pool = cx.global::<Pool>().0.clone();
            let lyrics = AsyncResource::new(
                cx,
                initial_path.clone(),
                load_lyrics_data(pool, initial_path),
            );

            cx.observe(&lyrics, |this: &mut NowPlayingLyrics, lyrics, cx| {
                if lyrics.read(cx).ready().is_some() {
                    this.reset_scroll();
                }
                cx.notify();
            })
            .detach();

            cx.observe(&current_track, |this: &mut NowPlayingLyrics, ct, cx| {
                let path = ct
                    .read(cx)
                    .as_ref()
                    .map(|track| track.get_path().to_path_buf());
                let pool = cx.global::<Pool>().0.clone();
                this.lyrics.update(cx, |lyrics, cx| {
                    lyrics.load(cx, path.clone(), load_lyrics_data(pool, path));
                });
                this.reset_scroll();
                cx.notify();
            })
            .detach();

            cx.observe(&position, |this: &mut NowPlayingLyrics, pos, cx| {
                let parsed = this
                    .lyrics
                    .read(cx)
                    .ready()
                    .and_then(|lyrics| lyrics.parsed.clone());
                let Some(parsed) = parsed else {
                    return;
                };

                let pos_ms = *pos.read(cx);
                let idx = parsed.partition_point(|line| line.time_ms <= pos_ms);
                let new_line = if idx == 0 { None } else { Some(idx - 1) };

                if new_line != this.last_active_line {
                    this.last_active_line = new_line;
                    this.follow_pending = new_line.is_some();
                    if new_line.is_none() {
                        this.scroll_follow.cancel();
                    }
                    cx.notify();
                }
            })
            .detach();

            Self {
                lyrics,
                last_active_line: None,
                scroll_handle: ScrollHandle::new(),
                follow_pending: false,
                follow_frame_scheduled: false,
                scroll_follow: SmoothScrollFollow::new(FOLLOW_ANIMATION_DURATION),
                last_user_interaction_at: None,
            }
        })
    }

    fn reset_scroll(&mut self) {
        self.last_active_line = None;
        self.follow_pending = false;
        self.scroll_follow.cancel();
        self.last_user_interaction_at = None;
        self.scroll_handle.set_offset(Point {
            x: px(0.0),
            y: px(0.0),
        });
    }

    fn register_user_interaction(&mut self) {
        self.last_user_interaction_at = Some(Instant::now());
        self.scroll_follow.cancel();
        self.follow_pending = self.last_active_line.is_some();
    }

    fn has_recent_user_interaction(&self) -> bool {
        self.last_user_interaction_at
            .is_some_and(|at| at.elapsed() < USER_INTERACTION_TIMEOUT)
    }

    fn needs_animation_frame(&self) -> bool {
        self.follow_pending || self.scroll_follow.is_active() || self.has_recent_user_interaction()
    }

    fn schedule_follow_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.follow_frame_scheduled {
            return;
        }

        self.follow_frame_scheduled = true;
        cx.on_next_frame(window, |this, window, cx| {
            this.follow_frame_scheduled = false;
            let reduced_motion = cx
                .global::<SettingsGlobal>()
                .model
                .read(cx)
                .interface
                .reduced_motion;
            this.advance_follow_animation(window, cx, reduced_motion);
        });
    }

    fn advance_follow_animation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        reduced_motion: bool,
    ) -> bool {
        if self.follow_pending {
            match self.compute_follow_target() {
                FollowTarget::PendingLayout => {
                    self.schedule_follow_frame(window, cx);
                    return false;
                }
                FollowTarget::NoScrollNeeded => {
                    self.follow_pending = false;
                }
                FollowTarget::Target(target_scroll_top) => {
                    let scroll_handle: ScrollableHandle = self.scroll_handle.clone().into();
                    if reduced_motion {
                        self.scroll_follow
                            .jump_to(&scroll_handle, target_scroll_top);
                    } else {
                        self.scroll_follow
                            .animate_to(&scroll_handle, target_scroll_top);
                    }
                    self.follow_pending = false;
                }
            }
        }

        let scroll_handle: ScrollableHandle = self.scroll_handle.clone().into();
        if reduced_motion {
            return self.scroll_follow.snap(&scroll_handle);
        }

        let changed = self.scroll_follow.advance(&scroll_handle);
        if changed {
            cx.notify();
        }
        changed
    }

    fn compute_follow_target(&self) -> FollowTarget {
        let Some(active_line) = self.last_active_line else {
            return FollowTarget::NoScrollNeeded;
        };

        let viewport = self.scroll_handle.bounds();
        if viewport.size.height <= px(0.0) {
            return FollowTarget::PendingLayout;
        }

        let Some(item_bounds) = self.scroll_handle.bounds_for_item(active_line) else {
            return FollowTarget::PendingLayout;
        };

        let max_scroll_top = self.scroll_handle.max_offset().y.max(px(0.0));
        let raw_offset_y = viewport.origin.y - item_bounds.origin.y + viewport.size.height / 2.0
            - item_bounds.size.height / 2.0;
        let target_scroll_top = (-raw_offset_y).max(px(0.0)).min(max_scroll_top);
        let current_scroll_top = -self.scroll_handle.offset().y;

        if (target_scroll_top - current_scroll_top).abs() <= px(0.1) {
            FollowTarget::NoScrollNeeded
        } else {
            FollowTarget::Target(target_scroll_top)
        }
    }
}

impl Render for NowPlayingLyrics {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced_motion = cx
            .global::<SettingsGlobal>()
            .model
            .read(cx)
            .interface
            .reduced_motion;

        let (text, muted, dim_floor) = {
            let theme = cx.global::<Theme>();
            // 浅色底上低透明度的深灰会直接消失，所以给远处歌词留一个更高的下限
            let dim_floor = if theme.is_light() { 0.52_f32 } else { 0.10_f32 };
            (theme.text, theme.text_secondary, dim_floor)
        };

        if self.needs_animation_frame() {
            if reduced_motion {
                self.advance_follow_animation(window, cx, true);
            } else {
                self.schedule_follow_frame(window, cx);
            }
        }

        let viewport = window.bounds().size;
        let width = viewport.width.as_f32();
        let height = viewport.height.as_f32();
        let compact = width < COMPACT_THRESHOLD;

        let active_size = if compact {
            (height * 0.036).clamp(15.0, 20.0)
        } else {
            (height * 0.032).clamp(17.0, 30.0)
        };
        let base_size = (active_size * 0.74).max(13.0);
        let pad_y = if height < 760.0 {
            14.0
        } else {
            (height * 0.18).clamp(12.0, 160.0)
        };

        let data = self.lyrics.read(cx).ready().cloned();

        let inner: AnyElement = match data {
            None => div().size_full().into_any_element(),
            Some(data) if data.content.is_none() => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .text_size(px(base_size))
                .text_color(muted)
                .child(icon(MICROPHONE).size(px(16.0)))
                .child(SharedString::from("暂无歌词"))
                .into_any_element(),
            Some(data) => match data.parsed {
                Some(parsed) => {
                    let active_line = self.last_active_line;
                    let scroll_handle = self.scroll_handle.clone();

                    let items = parsed.iter().enumerate().map(|(idx, line)| {
                        let time_ms = line.time_ms;

                        if line.text.trim().is_empty() {
                            return div()
                                .id(("np-lyric-blank", idx))
                                .w_full()
                                .flex_shrink_0()
                                .h(px(base_size * 1.2))
                                .into_any_element();
                        }

                        // 还没开始唱时把第一句点亮，避免整屏都是灰的
                        let highlight = active_line.or(Some(0));
                        let is_active = Some(idx) == highlight;
                        let distance = highlight
                            .map(|active| (idx as f32 - active as f32).abs())
                            .unwrap_or(99.0);
                        let opacity = if is_active {
                            1.0
                        } else {
                            (1.0 - distance * 0.22).max(dim_floor)
                        };

                        div()
                            .id(("np-lyric", idx))
                            .w_full()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .py(px(if is_active { 10.0 } else { 7.0 }))
                            .text_size(px(if is_active { active_size } else { base_size }))
                            .font_weight(if is_active {
                                FontWeight::BOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_active { text } else { muted })
                            .opacity(opacity)
                            .hover(|style| style.opacity(1.0).text_color(text))
                            .on_click(move |_, _, cx| {
                                cx.global::<PlaybackInterface>()
                                    .seek(time_ms as f64 / 1000.0 + 0.05);
                            })
                            .child(SharedString::from(line.text.clone()))
                            .into_any_element()
                    });

                    div()
                        .relative()
                        .size_full()
                        .id("np-lyrics-viewport")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.register_user_interaction();
                                cx.notify();
                            }),
                        )
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            this.register_user_interaction();
                            cx.notify();
                        }))
                        .child(
                            div()
                                .id("np-lyrics-scroll")
                                .size_full()
                                .flex()
                                .flex_col()
                                .py(px(pad_y))
                                .overflow_y_scroll()
                                .track_scroll(&scroll_handle)
                                .children(items),
                        )
                        .into_any_element()
                }
                None => {
                    let plain = data.content.unwrap_or_default();
                    let scroll_handle = self.scroll_handle.clone();

                    div()
                        .id("np-lyrics-plain")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&scroll_handle)
                        .text_size(px(base_size))
                        .text_color(text)
                        .child(SharedString::from(plain))
                        .into_any_element()
                }
            },
        };

        div().relative().size_full().overflow_hidden().child(inner)
    }
}

enum FollowTarget {
    PendingLayout,
    NoScrollNeeded,
    Target(Pixels),
}
