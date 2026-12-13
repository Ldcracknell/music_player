use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    canvas, div, px, relative,
};

use crate::model::{BackendCommand, LibraryItemKind, RepeatMode, format_duration_shared};
use crate::ui::components::{artwork_view, icon_button};
use crate::ui::icons::{Icon, icon, icon_spinning};
use crate::ui::theme::{
    ACCENT, ACCENT_HOVER, BG_ELEVATED, BG_SIDEBAR, BORDER, TEXT_MUTED, TEXT_PRIMARY,
    TEXT_SECONDARY, c,
};
use crate::ui::{ActiveDrag, AppleMusicApp, DirtyPanes, RightPanelMode};

pub fn render_player_bar(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let now_playing = app.playback.now_playing.as_ref();
    let thumb_size = app.thumb_art_size();
    let art_url = now_playing.and_then(|t| t.artwork_url.as_deref());
    let art_path = app.artwork_for(art_url, thumb_size, DirtyPanes::PLAYER_BAR);

    let title = now_playing
        .map(|t| t.title.clone())
        .unwrap_or_else(|| SharedString::new_static("Not Playing"));

    let cat_id_ref = now_playing.and_then(|t| t.effective_catalog_id());
    let in_library = cat_id_ref.is_some_and(|cid| app.library_catalog_song_ids.contains(cid));
    let can_add_lib = app.is_authorized && !in_library && cat_id_ref.is_some();
    let add_cat_id = cat_id_ref.map(str::to_string);

    let cover_el = artwork_view(art_path, 56.0, 7.0);
    let cover_node: AnyElement = if now_playing.is_some() {
        div()
            .id("player-cover")
            .flex_none()
            .cursor_pointer()
            .on_click(cx.listener(|this, _ev, _window, cx| {
                if let Some(track) = this.playback.now_playing.clone() {
                    this.open_track_album(&track, cx);
                }
            }))
            .child(cover_el)
            .into_any_element()
    } else {
        cover_el.into_any_element()
    };

    let subtitle_node: AnyElement = if let Some(track) = now_playing {
        let artist_name = track.artist.clone();
        let album_name = track.album.clone();
        let mut row = div()
            .flex()
            .items_center()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .id("player-artist")
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(c(TEXT_SECONDARY))
                    .hover(|s| s.text_color(c(TEXT_PRIMARY)))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        if let Some(track) = this.playback.now_playing.clone() {
                            this.open_track_artist(&track, cx);
                        }
                    }))
                    .child(artist_name),
            );
        if !album_name.is_empty() {
            row = row
                .child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(c(TEXT_MUTED))
                        .child("—"),
                )
                .child(
                    div()
                        .id("player-album")
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .hover(|s| s.text_color(c(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            if let Some(track) = this.playback.now_playing.clone() {
                                this.open_track_album(&track, cx);
                            }
                        }))
                        .child(album_name),
                );
        }
        row.into_any_element()
    } else {
        div()
            .truncate()
            .text_size(px(12.))
            .text_color(c(TEXT_SECONDARY))
            .child(SharedString::new_static("Select a song to start listening"))
            .into_any_element()
    };

    let mut left = div()
        .flex_1()
        .min_w(px(180.))
        .max_w(px(300.))
        .flex()
        .items_center()
        .gap_3()
        .child(cover_node)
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
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(TEXT_PRIMARY))
                        .child(title),
                )
                .child(subtitle_node),
        );

    if in_library {
        left = left.child(
            div()
                .w(px(28.))
                .h(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Check, 15.0, c(ACCENT))),
        );
    } else if can_add_lib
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

    let play_btn_icon: AnyElement = if app.playback.state.is_buffering() {
        icon_spinning(Icon::Loader, 16.0, c(TEXT_PRIMARY)).into_any_element()
    } else {
        let kind = if app.playback.state.is_playing() {
            Icon::Pause
        } else {
            Icon::Play
        };
        icon(kind, 16.0, c(TEXT_PRIMARY)).into_any_element()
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
        .min_w(px(280.))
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
                        .child(play_btn_icon),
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
                        .w(px(44.))
                        .text_right()
                        .text_size(px(11.))
                        .text_color(if seeking { c(ACCENT) } else { c(TEXT_MUTED) })
                        .child(format_duration_shared(cur_secs)),
                )
                .child(seek_bar)
                .child(
                    div()
                        .id("btn-time-remaining")
                        .w(px(46.))
                        .text_size(px(11.))
                        .text_color(c(TEXT_MUTED))
                        .hover(|s| s.text_color(c(TEXT_PRIMARY)))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.show_remaining_time = !this.show_remaining_time;
                            this.notify_panes(DirtyPanes::PLAYER_BAR, cx);
                        }))
                        .child(if app.show_remaining_time && dur_secs > 0.0 {
                            SharedString::from(format!(
                                "-{}",
                                format_duration_shared((dur_secs - cur_secs).max(0.0))
                            ))
                        } else {
                            format_duration_shared(dur_secs)
                        }),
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

    let mut vol_cluster = div()
        .id("volume-wheel-zone")
        .flex()
        .items_center()
        .gap_1p5()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
            let lines = match ev.delta {
                ScrollDelta::Lines(p) => f64::from(p.y),
                ScrollDelta::Pixels(p) => f64::from(f32::from(p.y)) / 40.0,
            };
            let step = (lines * 0.05).clamp(-0.15, 0.15);
            if step.abs() > 0.0001 {
                let next = (this.playback.volume + step).clamp(0.0, 1.0);
                this.set_volume(next, cx);
            }
        }))
        .child(
            icon_button("btn-mute", vol_icon, volume <= 0.01, 28.0).on_click(cx.listener(
                |this, _ev, _window, cx| {
                    this.toggle_mute(cx);
                },
            )),
        );

    if vol_dragging {
        vol_cluster = vol_cluster.child(
            div()
                .w(px(32.))
                .text_right()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(ACCENT))
                .child(format!("{}%", (volume * 100.0).round() as u32)),
        );
    }

    vol_cluster = vol_cluster.child(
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

    let right = div()
        .flex_1()
        .min_w(px(210.))
        .max_w(px(280.))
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
        .child(vol_cluster);

    div()
        .size_full()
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
                .child(div().w(relative(clamped)).flex_none().h(px(1.)))
                .child(
                    div()
                        .w(px(11.))
                        .h(px(11.))
                        .flex_none()
                        .ml(px(-11.0 * clamped))
                        .rounded(px(6.))
                        .bg(c(TEXT_PRIMARY)),
                ),
        );
    }

    container
}
