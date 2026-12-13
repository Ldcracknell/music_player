use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, point, px, rgba, uniform_list,
};

use crate::model::{BackendCommand, active_lyric_index, format_duration_shared};
use crate::ui::components::artwork_view;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_SOFT, BG_ELEVATED, BG_SIDEBAR, BG_SURFACE, BG_SURFACE_HOVER, BORDER,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{AppleMusicApp, DirtyPanes, RightPanelMode};

pub fn render_right_panel(
    app: &mut AppleMusicApp,
    mode: RightPanelMode,
    last_lyric_scroll: &mut Option<(SharedString, Option<usize>)>,
    _window: &mut Window,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let body = match mode {
        RightPanelMode::Queue => render_queue(app, cx),
        RightPanelMode::Lyrics => render_lyrics(app, last_lyric_scroll, cx),
    };

    let tab_queue = render_tab_btn("panel-tab-queue", "Up Next", RightPanelMode::Queue, mode, cx);
    let tab_lyrics = render_tab_btn("panel-tab-lyrics", "Lyrics", RightPanelMode::Lyrics, mode, cx);

    div()
        .size_full()
        .bg(c(BG_SIDEBAR))
        .border_l_1()
        .border_color(c(BORDER))
        .p_3()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(tab_queue)
                .child(tab_lyrics)
                .child(
                    div()
                        .id("panel-close-btn")
                        .w(px(28.))
                        .h(px(28.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.right_panel = None;
                            this.persist_ui_prefs();
                            this.notify_panes(
                                DirtyPanes::ROOT | DirtyPanes::MAIN | DirtyPanes::PLAYER_BAR,
                                cx,
                            );
                        }))
                        .child(icon(Icon::X, 15.0, c(TEXT_MUTED))),
                ),
        )
        .child(body)
        .into_any_element()
}

fn render_tab_btn(
    id: &'static str,
    label: &'static str,
    target: RightPanelMode,
    current: RightPanelMode,
    cx: &Context<AppleMusicApp>,
) -> impl IntoElement + use<> {
    let active = current == target;
    div()
        .id(id)
        .flex_1()
        .h(px(28.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active { c(ACCENT_SOFT) } else { c(BG_SURFACE) })
        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
        .text_size(px(12.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active { c(ACCENT) } else { c(TEXT_SECONDARY) })
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            this.right_panel = Some(target);
            this.persist_ui_prefs();
            this.notify_panes(DirtyPanes::RIGHT_PANEL | DirtyPanes::PLAYER_BAR, cx);
        }))
        .child(label)
}

fn render_queue(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let queue_len = app.playback.queue.len();
    if queue_len == 0 {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(c(TEXT_MUTED))
            .child("Your playback queue is empty.")
            .into_any_element();
    }

    let total_secs: f64 = app.playback.queue.iter().map(|t| t.duration_secs()).sum();
    let track_word = if queue_len == 1 { "track" } else { "tracks" };

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .px_1()
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(c(TEXT_MUTED))
                .child(format!(
                    "{queue_len} {track_word} · {}",
                    format_duration_shared(total_secs)
                )),
        )
        .child(
            div()
                .id("queue-clear-btn")
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)).text_color(c(TEXT_PRIMARY)))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1()
                .text_size(px(11.))
                .text_color(c(TEXT_SECONDARY))
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    let _ = this.cmd_tx.send(BackendCommand::ClearQueue);
                    this.set_notification("Cleared playback queue", false, cx);
                }))
                .child(icon(Icon::Trash2, 11.0, c(TEXT_SECONDARY)))
                .child("Clear"),
        );

    let list = div().flex_1().min_h_0().child(
        uniform_list(
            "queue-list",
            queue_len,
            cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                let thumb_size = this.thumb_art_size();
                let current_pos = this.playback.queue_position;
                let is_playing = this.playback.state.is_playing();
                let mut rows = Vec::with_capacity(range.len());

                for idx in range {
                    let Some(track) = this.playback.queue.get(idx) else {
                        continue;
                    };
                    let is_current = idx == current_pos;
                    let is_past = idx < current_pos;
                    let art_path = this.artwork_for(
                        track.artwork_url.as_deref(),
                        thumb_size,
                        DirtyPanes::RIGHT_PANEL,
                    );
                    let dur = format_duration_shared(track.duration_secs());
                    let title = track.title.clone();
                    let artist = track.artist.clone();

                    rows.push(
                        div()
                            .id(("queue-item", idx))
                            .group("queue-item")
                            .w_full()
                            .h(px(54.))
                            .px_2()
                            .rounded(px(7.))
                            .cursor_pointer()
                            .when(is_past, |el| el.opacity(0.55))
                            .bg(if is_current {
                                c(ACCENT_SOFT)
                            } else {
                                rgba(0)
                            })
                            .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .on_click(cx.listener(move |this, _ev, _window, _cx| {
                                let _ = this.cmd_tx.send(BackendCommand::PlayQueueIndex(idx));
                            }))
                            .child(artwork_view(art_path, 38.0, 5.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .min_w_0()
                                            .when(is_current, |el| {
                                                el.child(icon(
                                                    if is_playing {
                                                        Icon::Volume2
                                                    } else {
                                                        Icon::Pause
                                                    },
                                                    12.0,
                                                    c(ACCENT),
                                                ))
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(12.))
                                                    .font_weight(if is_current {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if is_current {
                                                        c(ACCENT)
                                                    } else {
                                                        c(TEXT_PRIMARY)
                                                    })
                                                    .child(title),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(11.))
                                            .text_color(c(TEXT_SECONDARY))
                                            .child(artist),
                                    ),
                            )
                            .child(
                                div()
                                    .id("queue-rm")
                                    .p_1()
                                    .rounded(px(5.))
                                    .opacity(0.0)
                                    .group_hover("queue-item", |s| s.opacity(1.0))
                                    .hover(|s| s.bg(c(BG_ELEVATED)))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        cx.stop_propagation();
                                        let _ = this
                                            .cmd_tx
                                            .send(BackendCommand::RemoveFromQueue(idx));
                                    }))
                                    .child(icon(Icon::Trash2, 13.0, c(TEXT_MUTED))),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .text_color(c(TEXT_MUTED))
                                    .child(dur),
                            )
                            .into_any_element(),
                    );
                }
                rows
            }),
        )
        .size_full()
        .track_scroll(&app.queue_scroll_handle),
    );

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(header)
        .child(list)
        .into_any_element()
}

fn render_lyrics(
    app: &mut AppleMusicApp,
    last_lyric_scroll: &mut Option<(SharedString, Option<usize>)>,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let Some(track) = app.playback.now_playing.as_ref() else {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(c(TEXT_MUTED))
            .child("Play a track to see lyrics.")
            .into_any_element();
    };

    let track_key = track.effective_play_id();
    let track_title = track.title.clone();
    let track_artist = track.artist.clone();

    let Some(lyrics) = app.lyrics_by_track.get(track_key).cloned() else {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(c(TEXT_MUTED))
            .child(if app.is_authorized {
                "Loading lyrics…"
            } else {
                "Sign in with Apple Music to view synced lyrics."
            })
            .into_any_element();
    };

    if lyrics.lines.is_empty() {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(13.))
            .text_color(c(TEXT_MUTED))
            .child("No lyrics available for this track.")
            .into_any_element();
    }

    let now_secs = app.current_playback_secs();
    let active_idx = active_lyric_index(&lyrics.lines, lyrics.is_synced, now_secs);

    let prev_track_changed =
        last_lyric_scroll.as_ref().map(|(k, _)| k.as_str()) != Some(track_key);
    let scroll_state_changed =
        prev_track_changed || last_lyric_scroll.as_ref().and_then(|(_, i)| *i) != active_idx;
    if scroll_state_changed {
        *last_lyric_scroll = Some((SharedString::from(track_key), active_idx));
        if prev_track_changed {
            app.lyrics_scroll_handle.set_offset(point(px(0.), px(0.)));
            if let Some(idx) = active_idx
                && idx > 0
            {
                app.lyrics_scroll_handle.scroll_to_item(idx);
            }
        } else if let Some(idx) = active_idx {
            let viewport = app.lyrics_scroll_handle.bounds();
            if viewport.size.height > px(0.)
                && let Some(item_bounds) = app.lyrics_scroll_handle.bounds_for_item(idx)
            {
                let max_off = app.lyrics_scroll_handle.max_offset();
                let target_y =
                    (viewport.center().y - item_bounds.center().y).clamp(-max_off.y, px(0.));
                app.lyrics_scroll_handle
                    .set_offset(point(px(0.), target_y));
            } else {
                app.lyrics_scroll_handle.scroll_to_item(idx);
            }
        }
    }

    let header = div()
        .px_2()
        .pb_2()
        .border_b_1()
        .border_color(c(BORDER))
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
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
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(TEXT_PRIMARY))
                        .child(track_title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(c(TEXT_SECONDARY))
                        .child(track_artist),
                ),
        )
        .when(lyrics.is_synced, |el| {
            el.child(
                div()
                    .flex_none()
                    .px_2()
                    .py(px(2.))
                    .rounded(px(10.))
                    .bg(c(ACCENT_SOFT))
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(ACCENT))
                    .child("Synced"),
            )
        });

    let mut col = div()
        .id("lyrics-scroll")
        .track_scroll(&app.lyrics_scroll_handle)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_2p5()
        .py_2();

    for (idx, line) in lyrics.lines.iter().enumerate() {
        let is_active = active_idx == Some(idx);
        let is_past = active_idx.is_some_and(|a| idx < a);
        let seek_to = line.begin_secs;
        let can_seek = lyrics.is_synced && seek_to.is_finite();

        let item = div()
            .id(("lyric-line", idx))
            .px_2p5()
            .py_1p5()
            .rounded(px(6.))
            .when(is_active, |el| {
                el.bg(c(ACCENT_SOFT))
                    .border_l_2()
                    .border_color(c(ACCENT))
            })
            .when(can_seek, |el| {
                el.cursor_pointer()
                    .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.seek_to_optimistic(seek_to);
                        this.notify_panes(DirtyPanes::PLAYER_BAR | DirtyPanes::RIGHT_PANEL, cx);
                    }))
            })
            .text_size(if is_active { px(17.) } else { px(14.) })
            .font_weight(if is_active {
                FontWeight::BOLD
            } else if lyrics.is_synced {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(if is_active || !lyrics.is_synced {
                c(TEXT_PRIMARY)
            } else if is_past {
                c(TEXT_MUTED)
            } else {
                c(TEXT_SECONDARY)
            })
            .child(line.text.clone());

        col = col.child(item);
    }

    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_2()
        .child(header)
        .child(col)
        .into_any_element()
}
