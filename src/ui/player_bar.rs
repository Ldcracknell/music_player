use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, StatefulInteractiveElement, Styled, canvas, div, px, relative,
};

use crate::model::{BackendCommand, LibraryItemKind, RepeatMode, format_duration_secs};
use crate::ui::components::{artwork_view, icon_button};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_HOVER, BG_ELEVATED, BG_SIDEBAR, BORDER, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY, c,
};
use crate::ui::{ActiveDrag, AppleMusicApp, RightPanelMode};

pub fn render_player_bar(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let now_playing = app.playback.now_playing.clone();
    let art_url = now_playing.as_ref().and_then(|t| t.artwork_url.clone());
    let art_path = app.artwork_for(art_url.as_deref(), 300);

    let title = now_playing
        .as_ref()
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Not Playing".to_string());
    let subtitle = now_playing
        .as_ref()
        .map(|t| {
            if t.album.is_empty() {
                t.artist.clone()
            } else {
                format!("{} — {}", t.artist, t.album)
            }
        })
        .unwrap_or_else(|| "Select a song to start listening".to_string());

    let can_add_lib = app.is_authorized
        && now_playing
            .as_ref()
            .and_then(|t| t.effective_catalog_id())
            .is_some();
    let add_cat_id = now_playing
        .as_ref()
        .and_then(|t| t.effective_catalog_id())
        .map(str::to_string);

    let mut left = div()
        .w(px(300.))
        .flex_none()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .child(artwork_view(art_path, 56.0, 7.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(c(TEXT_PRIMARY))
                        .child(title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .child(subtitle),
                ),
        );

    if can_add_lib
        && let Some(cat_id) = add_cat_id
    {
        left = left.child(
            icon_button("player-add-lib", Icon::Plus, false, 28.0).on_click(cx.listener(
                move |this, _ev, _window, _cx| {
                    let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                        kind: LibraryItemKind::Songs,
                        id: cat_id.clone(),
                    });
                },
            )),
        );
    }

    let shuffle_on = app.playback.shuffle.is_on();
    let repeat_mode = app.playback.repeat;
    let repeat_icon = match repeat_mode {
        RepeatMode::One => Icon::Repeat1,
        RepeatMode::None | RepeatMode::All => Icon::Repeat,
    };

    let play_icon = if app.playback.state.is_buffering() {
        Icon::Loader
    } else if app.playback.state.is_playing() {
        Icon::Pause
    } else {
        Icon::Play
    };

    let cur_secs = app
        .seek_drag_secs
        .unwrap_or_else(|| app.current_playback_secs());
    let dur_secs = app.playback.duration_secs.max(0.0);
    let progress = if dur_secs > 0.0 {
        (cur_secs / dur_secs).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let seeking = app.active_drag == ActiveDrag::Seek;

    let seek_bounds = app.seek_bar_bounds.clone();
    let seek_bar = div()
        .flex_1()
        .h(px(18.))
        .relative()
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                this.begin_seek_drag(ev.position.x, cx);
            }),
        )
        .child(render_slider_track(progress, ACCENT, seeking || dur_secs > 0.0))
        .child(
            canvas(
                move |bounds, _, _| {
                    seek_bounds.set(bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

    let center = div()
        .flex_1()
        .min_w_0()
        .max_w(px(560.))
        .flex()
        .flex_col()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    icon_button("btn-shuffle", Icon::Shuffle, shuffle_on, 30.0).on_click(
                        cx.listener(|this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::ToggleShuffle);
                        }),
                    ),
                )
                .child(
                    icon_button("btn-prev", Icon::SkipBack, false, 32.0).on_click(cx.listener(
                        |this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::Previous);
                        },
                    )),
                )
                .child(
                    div()
                        .id("btn-play-pause")
                        .w(px(38.))
                        .h(px(38.))
                        .rounded(px(19.))
                        .bg(c(ACCENT))
                        .hover(|s| s.bg(c(ACCENT_HOVER)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::TogglePlayPause);
                        }))
                        .child(icon(play_icon, 16.0, c(TEXT_PRIMARY))),
                )
                .child(
                    icon_button("btn-next", Icon::SkipForward, false, 32.0).on_click(cx.listener(
                        |this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::Next);
                        },
                    )),
                )
                .child(
                    icon_button(
                        "btn-repeat",
                        repeat_icon,
                        repeat_mode != RepeatMode::None,
                        30.0,
                    )
                    .on_click(cx.listener(|this, _ev, _window, _cx| {
                        let _ = this.cmd_tx.send(BackendCommand::CycleRepeat);
                    })),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .w(px(40.))
                        .text_right()
                        .text_size(px(11.))
                        .text_color(c(TEXT_MUTED))
                        .child(format_duration_secs(cur_secs)),
                )
                .child(seek_bar)
                .child(
                    div()
                        .w(px(40.))
                        .text_size(px(11.))
                        .text_color(c(TEXT_MUTED))
                        .child(format_duration_secs(dur_secs)),
                ),
        );

    let volume = app.playback.volume.clamp(0.0, 1.0) as f32;
    let vol_icon = if volume <= 0.01 {
        Icon::VolumeX
    } else if volume < 0.5 {
        Icon::Volume1
    } else {
        Icon::Volume2
    };
    let vol_dragging = app.active_drag == ActiveDrag::Volume;
    let vol_bounds = app.volume_bar_bounds.clone();

    let right = div()
        .w(px(270.))
        .flex_none()
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .child(
            icon_button(
                "btn-lyrics",
                Icon::MicVocal,
                app.right_panel == Some(RightPanelMode::Lyrics),
                30.0,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_right_panel(RightPanelMode::Lyrics, cx);
            })),
        )
        .child(
            icon_button(
                "btn-queue",
                Icon::ListMusic,
                app.right_panel == Some(RightPanelMode::Queue),
                30.0,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.toggle_right_panel(RightPanelMode::Queue, cx);
            })),
        )
        .child(
            icon_button("btn-mute", vol_icon, volume <= 0.01, 28.0).on_click(cx.listener(
                |this, _ev, _window, cx| {
                    this.toggle_mute(cx);
                },
            )),
        )
        .child(
            div()
                .w(px(94.))
                .h(px(18.))
                .relative()
                .flex()
                .items_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                        this.begin_volume_drag(ev.position.x, cx);
                    }),
                )
                .child(render_slider_track(
                    volume,
                    if vol_dragging { ACCENT } else { TEXT_SECONDARY },
                    true,
                ))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            vol_bounds.set(bounds);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                ),
        );

    div()
        .h(px(84.))
        .flex_none()
        .w_full()
        .bg(c(BG_SIDEBAR))
        .border_t_1()
        .border_color(c(BORDER))
        .px_4()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .child(left)
        .child(center)
        .child(right)
        .into_any_element()
}

fn render_slider_track(fraction: f32, fill_hex: u32, show_thumb: bool) -> impl IntoElement {
    let clamped = fraction.clamp(0.0, 1.0);
    let mut container = div()
        .w_full()
        .h(px(12.))
        .relative()
        .flex()
        .items_center()
        .child(
            div()
                .w_full()
                .h(px(5.))
                .rounded(px(3.))
                .bg(c(BG_ELEVATED))
                .overflow_hidden()
                .child(
                    div()
                        .w(relative(clamped))
                        .h_full()
                        .rounded(px(3.))
                        .bg(c(fill_hex)),
                ),
        );

    if show_thumb {
        container = container.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .child(div().w(relative(clamped)).h(px(1.)))
                .child(
                    div()
                        .w(px(11.))
                        .h(px(11.))
                        .ml(px(-11.0 * clamped))
                        .rounded(px(6.))
                        .bg(c(TEXT_PRIMARY)),
                ),
        );
    }

    container
}
