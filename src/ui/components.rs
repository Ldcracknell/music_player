use std::path::Path;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, img, px, rgba,
};

use crate::model::{Track, format_duration_secs};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_HOVER, ACCENT_SOFT, BG_BADGE, BG_ELEVATED, BG_SURFACE, BG_SURFACE_HOVER,
    BORDER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};

pub type ClickCallback = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub fn artwork_view(path: Option<Arc<Path>>, size_px: f32, radius_px: f32) -> Div {
    let base = div()
        .w(px(size_px))
        .h(px(size_px))
        .flex_none()
        .rounded(px(radius_px))
        .overflow_hidden()
        .bg(c(BG_ELEVATED))
        .border_1()
        .border_color(c(BORDER))
        .flex()
        .items_center()
        .justify_center();

    if let Some(p) = path {
        base.child(
            img(p)
                .w(px(size_px))
                .h(px(size_px))
                .object_fit(ObjectFit::Cover)
                .rounded(px(radius_px)),
        )
    } else {
        base.child(icon(
            Icon::Music,
            (size_px * 0.38).clamp(14.0, 40.0),
            c(TEXT_MUTED),
        ))
    }
}

pub fn explicit_badge() -> Div {
    div()
        .px_1()
        .h(px(15.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .bg(c(BG_BADGE))
        .text_color(c(TEXT_SECONDARY))
        .text_size(px(10.))
        .font_weight(FontWeight::BOLD)
        .child("E")
}

pub fn pill_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    pill_button_inner(id, None, label, primary)
}

pub fn pill_button_icon(
    id: impl Into<ElementId>,
    kind: Icon,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    pill_button_inner(id, Some(kind), label, primary)
}

fn pill_button_inner(
    id: impl Into<ElementId>,
    kind: Option<Icon>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    let (bg, hover_bg, text) = if primary {
        (ACCENT, ACCENT_HOVER, TEXT_PRIMARY)
    } else {
        (BG_ELEVATED, BG_SURFACE_HOVER, TEXT_PRIMARY)
    };

    let mut el = div()
        .id(id)
        .px_3()
        .py(px(6.))
        .rounded(px(8.))
        .bg(c(bg))
        .hover(move |s| s.bg(c(hover_bg)))
        .text_color(c(text))
        .text_size(px(13.))
        .font_weight(if primary {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .gap_1p5();

    if !primary {
        el = el.border_1().border_color(c(BORDER));
    }

    if let Some(k) = kind {
        el = el.child(icon(k, 14.0, c(text)));
    }

    el.child(label.into())
}

pub fn icon_button(
    id: impl Into<ElementId>,
    kind: Icon,
    active: bool,
    size_px: f32,
) -> Stateful<Div> {
    let fg = if active { c(ACCENT) } else { c(TEXT_SECONDARY) };
    let icon_size = (size_px * 0.52).clamp(13.0, 18.0);
    div()
        .id(id)
        .w(px(size_px))
        .h(px(size_px))
        .rounded(px(size_px / 2.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .bg(if active {
            c(ACCENT_SOFT)
        } else {
            c(BG_SURFACE)
        })
        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
        .child(icon(kind, icon_size, fg))
}

pub fn media_card(
    id: impl Into<ElementId>,
    artwork_path: Option<Arc<Path>>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_play: Option<ClickCallback>,
) -> AnyElement {
    let el_id = id.into();
    let group_name: SharedString = format!("card-grp-{el_id:?}").into();
    let play_id: SharedString = format!("card-play-{el_id:?}").into();

    let mut cover = div()
        .relative()
        .w(px(156.))
        .h(px(156.))
        .child(artwork_view(artwork_path, 156.0, 8.0));

    if let Some(play_cb) = on_play {
        cover = cover.child(
            div()
                .id(play_id)
                .absolute()
                .bottom_2()
                .right_2()
                .w(px(34.))
                .h(px(34.))
                .rounded_full()
                .bg(c(ACCENT))
                .hover(|s| s.bg(c(ACCENT_HOVER)))
                .opacity(0.0)
                .group_hover(group_name.clone(), |s| s.opacity(1.0))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    play_cb(ev, window, cx);
                })
                .child(icon(Icon::Play, 15.0, c(TEXT_PRIMARY))),
        );
    }

    div()
        .id(el_id)
        .group(group_name)
        .w(px(172.))
        .p_2()
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
        .flex()
        .flex_col()
        .gap_2()
        .on_click(on_click)
        .child(cover)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT_PRIMARY))
                        .truncate()
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .truncate()
                        .child(subtitle.into()),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub fn track_row(
    id_prefix: &str,
    row_index: usize,
    track: &Track,
    artwork_path: Option<Arc<Path>>,
    is_current: bool,
    is_playing: bool,
    show_album_col: bool,
    in_library: bool,
    on_play: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_play_next: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_play_later: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_add_library: Option<ClickCallback>,
    on_open_artist: Option<ClickCallback>,
    on_open_album: Option<ClickCallback>,
) -> AnyElement {
    let index_num = if track.track_number > 0 && !show_album_col {
        track.track_number.to_string()
    } else {
        (row_index + 1).to_string()
    };

    let row_group: SharedString = format!("{id_prefix}-grp-{row_index}").into();
    let duration_text = format_duration_secs(track.duration_secs());
    let title = track.title.clone();
    let artist = track.artist.clone();
    let album = track.album.clone();
    let explicit = track.explicit;

    let mut hover_actions = div()
        .flex()
        .items_center()
        .gap_1()
        .opacity(0.0)
        .group_hover(row_group.clone(), |s| s.opacity(1.0))
        .child(
            div()
                .id((SharedString::from(format!("{id_prefix}-next")), row_index))
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .bg(c(BG_ELEVATED))
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)).text_color(c(TEXT_PRIMARY)))
                .text_size(px(11.))
                .text_color(c(TEXT_SECONDARY))
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    on_play_next(ev, window, cx);
                })
                .child("+Next"),
        )
        .child(
            div()
                .id((SharedString::from(format!("{id_prefix}-later")), row_index))
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .bg(c(BG_ELEVATED))
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)).text_color(c(TEXT_PRIMARY)))
                .text_size(px(11.))
                .text_color(c(TEXT_SECONDARY))
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    on_play_later(ev, window, cx);
                })
                .child("+Later"),
        );

    if let Some(on_add) = on_add_library {
        hover_actions = hover_actions.child(
            div()
                .id((SharedString::from(format!("{id_prefix}-lib")), row_index))
                .px_2()
                .py(px(3.))
                .rounded(px(6.))
                .bg(c(BG_ELEVATED))
                .hover(|s| s.bg(c(ACCENT_SOFT)).text_color(c(ACCENT)))
                .text_size(px(11.))
                .text_color(c(TEXT_SECONDARY))
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    on_add(ev, window, cx);
                })
                .child("+Lib"),
        );
    }

    let mut right_actions = div()
        .flex()
        .items_center()
        .gap_1p5()
        .flex_none()
        .child(hover_actions);

    if in_library {
        right_actions = right_actions.child(
            div()
                .w(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Check, 13.0, c(TEXT_MUTED))),
        );
    }

    right_actions = right_actions.child(
        div()
            .w(px(46.))
            .text_right()
            .text_size(px(12.))
            .text_color(c(TEXT_MUTED))
            .child(duration_text),
    );

    let mut play_region = div()
        .id((SharedString::from(format!("{id_prefix}-play")), row_index))
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .cursor_pointer()
        .on_click(on_play)
        .child(
            div()
                .w(px(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(if is_current {
                    c(ACCENT)
                } else {
                    c(TEXT_MUTED)
                })
                .child(if is_current {
                    let kind = if is_playing {
                        Icon::Volume2
                    } else {
                        Icon::Pause
                    };
                    icon(kind, 14.0, c(ACCENT)).into_any_element()
                } else {
                    div().child(index_num).into_any_element()
                }),
        );

    if show_album_col {
        play_region = play_region.child(artwork_view(artwork_path, 40.0, 6.0));
    }

    let mut title_line = div()
        .flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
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
        );
    if explicit {
        title_line = title_line.child(explicit_badge());
    }

    let artist_el: AnyElement = if let Some(open_artist) = on_open_artist {
        div()
            .id((SharedString::from(format!("{id_prefix}-art")), row_index))
            .min_w_0()
            .max_w_full()
            .truncate()
            .text_size(px(12.))
            .text_color(c(TEXT_SECONDARY))
            .hover(|s| s.text_color(c(TEXT_PRIMARY)))
            .cursor_pointer()
            .on_click(move |ev, window, cx| {
                cx.stop_propagation();
                open_artist(ev, window, cx);
            })
            .child(artist)
            .into_any_element()
    } else {
        div()
            .min_w_0()
            .max_w_full()
            .truncate()
            .text_size(px(12.))
            .text_color(c(TEXT_SECONDARY))
            .child(artist)
            .into_any_element()
    };

    play_region = play_region.child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(title_line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .child(artist_el),
            ),
    );

    if show_album_col {
        let album_el: AnyElement = if let Some(open_album) = on_open_album {
            div()
                .id((SharedString::from(format!("{id_prefix}-alb")), row_index))
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(px(12.))
                .text_color(c(TEXT_SECONDARY))
                .hover(|s| s.text_color(c(TEXT_PRIMARY)))
                .cursor_pointer()
                .on_click(move |ev, window, cx| {
                    cx.stop_propagation();
                    open_album(ev, window, cx);
                })
                .child(album)
                .into_any_element()
        } else {
            div()
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(px(12.))
                .text_color(c(TEXT_SECONDARY))
                .child(album)
                .into_any_element()
        };

        play_region = play_region.child(
            div()
                .flex_1()
                .max_w(px(220.))
                .min_w(px(80.))
                .flex()
                .items_center()
                .child(album_el),
        );
    }

    div()
        .group(row_group)
        .w_full()
        .h(px(54.))
        .px_3()
        .rounded(px(8.))
        .bg(if is_current {
            c(ACCENT_SOFT)
        } else {
            rgba(0)
        })
        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
        .flex()
        .items_center()
        .gap_2()
        .child(play_region)
        .child(right_actions)
        .into_any_element()
}
