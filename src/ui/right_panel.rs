use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};

use crate::model::{BackendCommand, format_duration_secs};
use crate::ui::components::artwork_view;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_SOFT, BG_SIDEBAR, BG_SURFACE, BG_SURFACE_HOVER, BORDER, TEXT_MUTED,
    TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{AppleMusicApp, RightPanelMode};

pub fn render_right_panel(
    app: &mut AppleMusicApp,
    mode: RightPanelMode,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let body = match mode {
        RightPanelMode::Queue => render_queue(app, cx),
        RightPanelMode::Lyrics => render_lyrics(app, cx),
    };

    let tab_queue = render_tab_btn("panel-tab-queue", "Up Next", RightPanelMode::Queue, mode, cx);
    let tab_lyrics = render_tab_btn("panel-tab-lyrics", "Lyrics", RightPanelMode::Lyrics, mode, cx);

    div()
        .w(px(320.))
        .flex_none()
        .h_full()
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
                            cx.notify();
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
        .text_color(if active { c(ACCENT) } else { c(TEXT_SECONDARY) })
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            this.right_panel = Some(target);
            cx.notify();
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

    let current_pos = app.playback.queue_position;
    let queue_snapshot = app.playback.queue.clone();

    let mut list = div()
        .id("queue-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_1();

    for (idx, track) in queue_snapshot.iter().enumerate() {
        let is_current = idx == current_pos;
        let art_path = app.artwork_for(track.artwork_url.as_deref(), 128);
        let dur = format_duration_secs(track.duration_secs());

        list = list.child(
            div()
                .id(("queue-item", idx))
                .px_2()
                .py_1p5()
                .rounded(px(7.))
                .cursor_pointer()
                .bg(if is_current {
                    c(ACCENT_SOFT)
                } else {
                    c(BG_SIDEBAR)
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
                                .truncate()
                                .text_size(px(12.))
                                .text_color(if is_current {
                                    c(ACCENT)
                                } else {
                                    c(TEXT_PRIMARY)
                                })
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(c(TEXT_SECONDARY))
                                .child(track.artist.clone()),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(TEXT_MUTED))
                        .child(dur),
                ),
        );
    }

    list.into_any_element()
}

fn render_lyrics(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let Some(track) = &app.playback.now_playing else {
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

    let track_key = track.effective_play_id().to_string();
    let Some(lyrics) = app.lyrics_by_track.get(&track_key).cloned() else {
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
    let active_idx = lyrics
        .lines
        .iter()
        .enumerate()
        .rev()
        .find(|(_, line)| now_secs >= line.begin_secs)
        .map(|(idx, _)| idx);

    let mut col = div()
        .id("lyrics-scroll")
        .track_scroll(&app.lyrics_scroll_handle)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap_3()
        .py_2();

    for (idx, line) in lyrics.lines.iter().enumerate() {
        let is_active = active_idx == Some(idx);
        let is_past = active_idx.map(|a| idx < a).unwrap_or(false);
        let seek_to = line.begin_secs;

        col = col.child(
            div()
                .id(("lyric-line", idx))
                .px_2()
                .py_1()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                .text_size(if is_active { px(17.) } else { px(14.) })
                .text_color(if is_active {
                    c(TEXT_PRIMARY)
                } else if is_past {
                    c(TEXT_MUTED)
                } else {
                    c(TEXT_SECONDARY)
                })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.playback.current_time_secs = seek_to;
                    this.last_time_sync = std::time::Instant::now();
                    let _ = this.cmd_tx.send(BackendCommand::Seek(seek_to));
                    cx.notify();
                }))
                .child(line.text.clone()),
        );
    }

    col.into_any_element()
}
