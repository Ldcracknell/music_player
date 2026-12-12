use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, div, px, rgba, uniform_list,
};

use crate::model::{
    Album, BackendCommand, ContainerKind, DetailContent, LibraryItemKind, Playlist, Track,
    format_duration_secs, format_release_date,
};
use crate::ui::components::{
    ClickCallback, artwork_view, media_card, pill_button, pill_button_icon, track_row,
};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_HOVER, ACCENT_SOFT, BG_ELEVATED, BG_SURFACE, BG_SURFACE_HOVER, BG_WINDOW,
    BORDER, STATUS_ERROR, STATUS_READY, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{AlbumSortField, AppleMusicApp, DetailKey, FocusedInput, NavRoute, SongSortField};

pub fn render_main_area(
    app: &mut AppleMusicApp,
    main_width: Pixels,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let show_album_col = main_width >= px(640.);
    let header = render_top_bar(app, cx);
    let content = match app.active_route.clone() {
        NavRoute::Home => render_home_view(app, show_album_col, cx),
        NavRoute::NewReleases => render_new_releases_view(app, show_album_col, cx),
        NavRoute::Charts => render_charts_view(app, show_album_col, cx),
        NavRoute::Search => render_search_view(app, show_album_col, cx),
        NavRoute::LibrarySongs => render_library_songs_view(app, show_album_col, cx),
        NavRoute::LibraryAlbums => render_library_albums_view(app, main_width, cx),
        NavRoute::LibraryArtists => render_library_artists_view(app, cx),
        NavRoute::Detail(key) => render_detail_view(app, &key, show_album_col, cx),
    };

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .bg(c(BG_WINDOW))
        .flex()
        .flex_col()
        .child(header)
        .child(div().flex_1().min_h_0().flex().flex_col().child(content))
        .into_any_element()
}

fn nav_arrow_btn(
    id: &'static str,
    kind: Icon,
    enabled: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let fg = if enabled {
        c(TEXT_PRIMARY)
    } else {
        c(TEXT_MUTED)
    };
    div()
        .id(id)
        .w(px(30.))
        .h(px(30.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .bg(c(BG_SURFACE))
        .border_1()
        .border_color(c(BORDER))
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                .on_click(on_click)
        })
        .child(icon(kind, 16.0, fg))
}

fn render_top_bar(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let can_back = !app.nav_stack.is_empty();
    let can_forward = !app.forward_stack.is_empty();
    let title = match &app.active_route {
        NavRoute::Home => "Home".to_string(),
        NavRoute::NewReleases => "New Releases".to_string(),
        NavRoute::Charts => "Top Charts".to_string(),
        NavRoute::Search => "Catalog Search".to_string(),
        NavRoute::LibrarySongs => format!("Songs ({})", app.filtered_song_indices.len()),
        NavRoute::LibraryAlbums => format!("Albums ({})", app.filtered_album_indices.len()),
        NavRoute::LibraryArtists => format!("Artists ({})", app.filtered_artist_indices.len()),
        NavRoute::Detail(key) => key.title().to_string(),
    };

    let show_filter = matches!(
        app.active_route,
        NavRoute::LibrarySongs | NavRoute::LibraryAlbums | NavRoute::LibraryArtists
    );

    let mut row = div()
        .h(px(54.))
        .flex_none()
        .px_5()
        .border_b_1()
        .border_color(c(BORDER))
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(nav_arrow_btn(
                            "top-back-btn",
                            Icon::ChevronLeft,
                            can_back,
                            cx.listener(|this, _ev, _window, cx| {
                                this.go_back(cx);
                            }),
                        ))
                        .child(nav_arrow_btn(
                            "top-forward-btn",
                            Icon::ChevronRight,
                            can_forward,
                            cx.listener(|this, _ev, _window, cx| {
                                this.go_forward(cx);
                            }),
                        )),
                )
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(TEXT_PRIMARY))
                        .truncate()
                        .child(title),
                ),
        );

    let mut right = div().flex().items_center().gap_2p5();

    if let Some((msg, is_err, _)) = &app.notification {
        right = right.child(
            div()
                .id("top-notification-toast")
                .px_2p5()
                .py_1()
                .rounded(px(7.))
                .bg(c(BG_ELEVATED))
                .border_1()
                .border_color(if *is_err {
                    c(STATUS_ERROR)
                } else {
                    c(STATUS_READY)
                })
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(c(TEXT_PRIMARY))
                .max_w(px(360.))
                .truncate()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.notification = None;
                    cx.notify();
                }))
                .child(msg.clone()),
        );
    }

    if show_filter {
        let filter_focused = app.focused_input == FocusedInput::LibraryFilter;
        let empty = app.library_filter.is_empty();
        let filter_selected = filter_focused && app.select_all_active && !empty;
        let text = if empty {
            if filter_focused {
                "Type to filter…".to_string()
            } else {
                "Filter library…".to_string()
            }
        } else if filter_focused && !filter_selected {
            format!("{}|", app.library_filter)
        } else {
            app.library_filter.clone()
        };
        right = right.child(
            div()
                .id("library-filter-box")
                .w(px(230.))
                .h(px(32.))
                .px_2p5()
                .rounded(px(8.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(if filter_focused {
                    c(ACCENT)
                } else {
                    c(BORDER)
                })
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.focused_input = FocusedInput::LibraryFilter;
                    this.select_all_active = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .min_w_0()
                                .max_w_full()
                                .truncate()
                                .rounded(px(3.))
                                .px(if filter_selected { px(3.) } else { px(0.) })
                                .bg(if filter_selected {
                                    c(ACCENT_SOFT)
                                } else {
                                    rgba(0)
                                })
                                .text_size(px(12.))
                                .text_color(if empty {
                                    c(TEXT_MUTED)
                                } else {
                                    c(TEXT_PRIMARY)
                                })
                                .child(text),
                        ),
                )
                .when(!empty, |el| {
                    el.child(
                        div()
                            .id("library-filter-clear")
                            .p(px(2.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(c(BG_ELEVATED)))
                            .on_click(cx.listener(|this, _ev, window, cx| {
                                cx.stop_propagation();
                                this.library_filter.clear();
                                this.select_all_active = false;
                                this.focused_input = FocusedInput::LibraryFilter;
                                window.focus(&this.focus_handle, cx);
                                this.recompute_library_filters();
                                cx.notify();
                            }))
                            .child(icon(Icon::X, 13.0, c(TEXT_MUTED))),
                    )
                }),
        );
    }

    if app.active_route == NavRoute::NewReleases && app.is_authorized {
        right = right.child(
            pill_button_icon("new-releases-refresh-btn", Icon::RefreshCw, "Refresh", false)
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    let _ = this
                        .cmd_tx
                        .send(BackendCommand::FetchNewReleases { force: true });
                    this.set_notification("Refreshing New Releases…", false, cx);
                })),
        );
    }

    row = row.child(right);
    row.into_any_element()
}

fn render_home_view(
    app: &mut AppleMusicApp,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let mut scroll = div()
        .id("home-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_6();

    if !app.is_authorized {
        scroll = scroll.child(
            div()
                .p_5()
                .rounded(px(12.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(TEXT_PRIMARY))
                                .child("Sign in to unlock your Apple Music library & full tracks"),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(c(TEXT_SECONDARY))
                                .child("One-click Apple sign-in opens the official login window once, saves your session cleanly, and syncs your songs, albums, playlists, and synced lyrics."),
                        ),
                )
                .child(
                    pill_button("home-signin-cta", "Sign In with Apple", true).on_click(
                        cx.listener(|this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::StartSignIn);
                        }),
                    ),
                ),
        );
    } else if app.preview_only {
        scroll = scroll.child(
            div()
                .px_4()
                .py_3()
                .rounded(px(10.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(c(STATUS_WARN))
                .flex()
                .items_center()
                .gap_3()
                .child(icon(Icon::Music2, 16.0, c(STATUS_WARN)))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .child("Preview mode active: this Apple account does not currently have an active Apple Music subscription, so playback is limited to track previews."),
                ),
        );
    }

    let home = Arc::clone(&app.home);
    let charts = Arc::clone(&app.charts);

    if !home.recently_played_albums.is_empty() || !home.recently_played_playlists.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in home.recently_played_albums.iter().enumerate() {
            shelf = shelf.child(render_album_card(app, "home-rec-alb", i, album, cx));
        }
        for (i, pl) in home.recently_played_playlists.iter().enumerate() {
            shelf = shelf.child(render_playlist_card(app, "home-rec-pl", i, pl, cx));
        }
        scroll = scroll.child(section_block("Recently Played", shelf));
    }

    if !home.recently_played_tracks.is_empty() {
        let tracks: Arc<[Track]> = Arc::from(home.recently_played_tracks.as_slice());
        scroll = scroll.child(section_block(
            "Recent Tracks",
            render_static_track_list(app, "home-recent-trk", tracks, show_album_col, cx),
        ));
    }

    for (g_idx, group) in home.recommendations.iter().enumerate() {
        if group.albums.is_empty() && group.playlists.is_empty() && group.tracks.is_empty() {
            continue;
        }
        let mut body = div().flex().flex_col().gap_3();
        if !group.albums.is_empty() || !group.playlists.is_empty() {
            let mut shelf = div().flex().flex_wrap().gap_3();
            for (i, album) in group.albums.iter().enumerate() {
                let prefix = format!("rec-{g_idx}-alb");
                shelf = shelf.child(render_album_card_dyn(app, &prefix, i, album, cx));
            }
            for (i, pl) in group.playlists.iter().enumerate() {
                let prefix = format!("rec-{g_idx}-pl");
                shelf = shelf.child(render_playlist_card_dyn(app, &prefix, i, pl, cx));
            }
            body = body.child(shelf);
        }
        if !group.tracks.is_empty() {
            let prefix = format!("rec-{g_idx}-trk");
            let tracks: Arc<[Track]> = Arc::from(group.tracks.as_slice());
            body = body.child(render_static_track_list(
                app,
                &prefix,
                tracks,
                show_album_col,
                cx,
            ));
        }
        scroll = scroll.child(section_block_owned(group.title.clone(), body));
    }

    if !charts.albums.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in charts.albums.iter().take(12).enumerate() {
            shelf = shelf.child(render_album_card(app, "home-chart-alb", i, album, cx));
        }
        scroll = scroll.child(section_block("Top Albums", shelf));
    }
    if !charts.songs.is_empty() {
        let n = charts.songs.len().min(10);
        let top10: Arc<[Track]> = Arc::from(&charts.songs[..n]);
        scroll = scroll.child(section_block(
            "Top Songs",
            render_static_track_list(app, "home-chart-trk", top10, show_album_col, cx),
        ));
    }

    scroll.into_any_element()
}

fn render_new_releases_view(
    app: &mut AppleMusicApp,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let feed = Arc::clone(&app.new_releases);
    let guest_albums = Arc::clone(&app.guest_recent_albums);

    let mut scroll = div()
        .id("new-releases-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_6();

    if !app.is_authorized {
        scroll = scroll.child(
            div()
                .p_5()
                .rounded(px(12.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(TEXT_PRIMARY))
                                .child("Sign in to see New Releases from your artists"),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(c(TEXT_SECONDARY))
                                .child("Connect your Apple Music account to load personalized new albums and singles from artists you listen to, plus your weekly New Music Mix."),
                        ),
                )
                .child(
                    pill_button("nr-signin-cta", "Sign In with Apple", true).on_click(
                        cx.listener(|this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::StartSignIn);
                        }),
                    ),
                ),
        );

        if !guest_albums.is_empty() {
            let mut shelf = div().flex().flex_wrap().gap_3();
            for (i, album) in guest_albums.iter().enumerate() {
                shelf = shelf.child(render_release_card(app, "nr-guest-alb", i, album, cx));
            }
            scroll = scroll.child(section_block("Recent Chart Albums", shelf));
        }

        return scroll.into_any_element();
    }

    if feed.is_empty() {
        return empty_state("Loading New Releases from artists you listen to…");
    }

    if let Some(mix) = &feed.new_music_mix {
        let art_path = app.artwork_for(mix.artwork_url.as_deref(), 300);
        let subtitle = mix
            .description
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Fresh tracks from artists you listen to, updated weekly.".to_string());
        let pl_id_play = mix.id.clone();
        let pl_id_open = mix.id.clone();
        let pl_name = mix.name.clone();
        let mix_title = mix.name.clone();
        let is_lib = mix.is_library;

        scroll = scroll.child(
            div()
                .p_4()
                .rounded(px(12.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .flex()
                .items_center()
                .gap_4()
                .child(artwork_view(art_path, 88.0, 8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(ACCENT))
                                .child("MADE FOR YOU"),
                        )
                        .child(
                            div()
                                .text_size(px(18.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(TEXT_PRIMARY))
                                .truncate()
                                .child(mix_title),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(c(TEXT_SECONDARY))
                                .line_clamp(2)
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_none()
                        .child(
                            pill_button_icon("nr-mix-play", Icon::Play, "Play", true).on_click(
                                cx.listener(move |this, _ev, _window, _cx| {
                                    this.play_container(
                                        ContainerKind::Playlist,
                                        pl_id_play.clone(),
                                        None,
                                    );
                                }),
                            ),
                        )
                        .child(pill_button("nr-mix-open", "Open", false).on_click(
                            cx.listener(move |this, _ev, _window, cx| {
                                this.open_playlist(
                                    pl_id_open.clone(),
                                    is_lib,
                                    pl_name.clone(),
                                    cx,
                                );
                            }),
                        )),
                ),
        );
    }

    if !feed.for_you.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in feed.for_you.iter().enumerate() {
            shelf = shelf.child(render_release_card(app, "nr-for-you", i, album, cx));
        }
        scroll = scroll.child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(TEXT_PRIMARY))
                                .child("New Releases for You"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(TEXT_SECONDARY))
                                .child("Latest albums & singles from artists you listen to"),
                        ),
                )
                .child(shelf),
        );
    }

    for (g_idx, group) in feed.extra_shelves.iter().enumerate() {
        if group.albums.is_empty() && group.playlists.is_empty() && group.tracks.is_empty() {
            continue;
        }
        let mut body = div().flex().flex_col().gap_3();
        if !group.albums.is_empty() || !group.playlists.is_empty() {
            let mut shelf = div().flex().flex_wrap().gap_3();
            let alb_prefix = format!("nr-extra-{g_idx}-alb");
            let pl_prefix = format!("nr-extra-{g_idx}-pl");
            for (i, album) in group.albums.iter().enumerate() {
                shelf = shelf.child(render_release_card(app, &alb_prefix, i, album, cx));
            }
            for (i, pl) in group.playlists.iter().enumerate() {
                shelf = shelf.child(render_playlist_card_dyn(app, &pl_prefix, i, pl, cx));
            }
            body = body.child(shelf);
        }
        if !group.tracks.is_empty() {
            let trk_prefix = format!("nr-extra-{g_idx}-trk");
            let tracks: Arc<[Track]> = Arc::from(group.tracks.as_slice());
            body = body.child(render_static_track_list(
                app,
                &trk_prefix,
                tracks,
                show_album_col,
                cx,
            ));
        }
        scroll = scroll.child(section_block_owned(group.title.clone(), body));
    }

    scroll.into_any_element()
}

fn render_charts_view(
    app: &mut AppleMusicApp,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let charts = Arc::clone(&app.charts);

    if charts.songs.is_empty() && charts.albums.is_empty() {
        return empty_state("Loading Top Charts from Apple Music…");
    }

    let mut scroll = div()
        .id("charts-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_6();

    if !charts.songs.is_empty() {
        let songs: Arc<[Track]> = Arc::from(charts.songs.as_slice());
        scroll = scroll.child(section_block(
            "Top Songs",
            render_static_track_list(app, "charts-song", songs, show_album_col, cx),
        ));
    }

    if !charts.albums.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in charts.albums.iter().enumerate() {
            shelf = shelf.child(render_album_card(app, "charts-alb", i, album, cx));
        }
        scroll = scroll.child(section_block("Top Albums", shelf));
    }

    if !charts.playlists.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, pl) in charts.playlists.iter().enumerate() {
            shelf = shelf.child(render_playlist_card(app, "charts-pl", i, pl, cx));
        }
        scroll = scroll.child(section_block("Top Playlists", shelf));
    }

    scroll.into_any_element()
}

fn render_search_view(
    app: &mut AppleMusicApp,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if app.search_loading {
        return empty_state("Searching Apple Music catalog…");
    }

    let search_error = app.search_error.clone();

    let Some(res) = app.search_results.clone() else {
        let mut landing = div()
            .flex_1()
            .p_6()
            .flex()
            .flex_col()
            .gap_5();

        if let Some(err) = search_error {
            landing = landing.child(search_error_banner(&err));
        }

        landing = landing.child(
            div()
                .p_5()
                .rounded(px(12.))
                .bg(c(BG_SURFACE))
                .border_1()
                .border_color(c(BORDER))
                .text_size(px(13.))
                .text_color(c(TEXT_SECONDARY))
                .child("Press / or Ctrl+K, type an artist, album, or song, and press Enter."),
        );

        if app.search_query.is_empty() && !app.recent_searches.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_2();
            for (idx, term) in app.recent_searches.iter().enumerate() {
                let query = term.clone();
                chips = chips.child(
                    pill_button(("recent-search", idx), term.clone(), false).on_click(
                        cx.listener(move |this, _ev, _window, cx| {
                            this.search_query = query.clone();
                            this.trigger_catalog_search(cx);
                        }),
                    ),
                );
            }
            landing = landing.child(section_block("Recent Searches", chips));
        }

        return landing.into_any_element();
    };

    if res.songs.is_empty()
        && res.albums.is_empty()
        && res.artists.is_empty()
        && res.playlists.is_empty()
    {
        if let Some(err) = search_error {
            return div()
                .flex_1()
                .p_6()
                .flex()
                .flex_col()
                .gap_4()
                .child(search_error_banner(&err))
                .child(empty_state(&format!(
                    "No catalog results found for \"{}\".",
                    res.query
                )))
                .into_any_element();
        }
        return empty_state(&format!("No catalog results found for \"{}\".", res.query));
    }

    let mut scroll = div()
        .id("search-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_6();

    if let Some(err) = search_error {
        scroll = scroll.child(search_error_banner(&err));
    }

    if !res.songs.is_empty() {
        let songs: Arc<[Track]> = Arc::from(res.songs.as_slice());
        scroll = scroll.child(section_block(
            "Songs",
            render_static_track_list(app, "search-song", songs, show_album_col, cx),
        ));
    }

    if !res.albums.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in res.albums.iter().enumerate() {
            shelf = shelf.child(render_album_card(app, "search-alb", i, album, cx));
        }
        scroll = scroll.child(section_block("Albums", shelf));
    }

    if !res.artists.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_2();
        for (i, artist) in res.artists.iter().enumerate() {
            let aid = artist.id.clone();
            let aname = artist.name.clone();
            let is_lib = artist.is_library;
            let art_path = app.artwork_for(artist.artwork_url.as_deref(), 128);
            shelf = shelf.child(
                div()
                    .id(("search-artist", i))
                    .px_3()
                    .py_2()
                    .rounded(px(10.))
                    .bg(c(BG_SURFACE))
                    .border_1()
                    .border_color(c(BORDER))
                    .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_artist(aid.clone(), is_lib, aname.clone(), cx);
                    }))
                    .child(artwork_view(art_path, 36.0, 18.0))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(c(TEXT_PRIMARY))
                            .child(artist.name.clone()),
                    ),
            );
        }
        scroll = scroll.child(section_block("Artists", shelf));
    }

    if !res.playlists.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, pl) in res.playlists.iter().enumerate() {
            shelf = shelf.child(render_playlist_card(app, "search-pl", i, pl, cx));
        }
        scroll = scroll.child(section_block("Playlists", shelf));
    }

    scroll.into_any_element()
}

fn render_library_songs_view(
    app: &mut AppleMusicApp,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if !app.is_authorized && app.library_songs.is_empty() {
        return empty_state("Sign in with Apple Music to load your personal song library.");
    }
    let count = app.filtered_song_indices.len();
    if count == 0 {
        return empty_state(if app.library_songs.is_empty() {
            "Loading your library songs…"
        } else {
            "No songs match your filter."
        });
    }

    let (active_sort, sort_asc) = app.song_sort;
    let sort_options = [
        (SongSortField::Default, "Added"),
        (SongSortField::Title, "Title"),
        (SongSortField::Artist, "Artist"),
        (SongSortField::Album, "Album"),
        (SongSortField::Duration, "Duration"),
    ];

    let mut sort_pills = div().flex().items_center().gap_1();
    for (idx, (field, label)) in sort_options.into_iter().enumerate() {
        let is_active = active_sort == field;
        let text = if is_active && field != SongSortField::Default {
            format!("{label} {}", if sort_asc { "↑" } else { "↓" })
        } else {
            label.to_string()
        };
        sort_pills = sort_pills.child(sort_pill_btn(
            ("song-sort", idx),
            text,
            is_active,
            cx.listener(move |this, _ev, _window, cx| {
                this.set_song_sort(field, cx);
            }),
        ));
    }

    let actions = div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            pill_button_icon("lib-songs-play", Icon::Play, "Play All", false).on_click(
                cx.listener(|this, _ev, _window, _cx| {
                    this.play_filtered_library_songs(None, None);
                }),
            ),
        )
        .child(
            pill_button_icon("lib-songs-shuffle", Icon::Shuffle, "Shuffle", true).on_click(
                cx.listener(|this, _ev, _window, _cx| {
                    this.play_filtered_library_songs(None, Some(true));
                }),
            ),
        );

    div()
        .flex_1()
        .min_h_0()
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(c(TEXT_SECONDARY))
                                .child(format!("{count} songs")),
                        )
                        .child(sort_pills),
                )
                .child(actions),
        )
        .child(
            div().flex_1().min_h_0().child(
                uniform_list(
                    "library-songs-list",
                    count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                        let now_playing = this.playback.now_playing.clone();
                        let is_playing = this.playback.state.is_playing();
                        let mut rows = Vec::with_capacity(range.len());

                        for vis_idx in range {
                            let Some(&song_idx) = this.filtered_song_indices.get(vis_idx) else {
                                continue;
                            };
                            let Some(track) = this.library_songs.get(song_idx) else {
                                continue;
                            };
                            let art_path = if show_album_col {
                                this.artwork_for(track.artwork_url.as_deref(), 128)
                            } else {
                                None
                            };
                            let is_current = now_playing
                                .as_ref()
                                .is_some_and(|np| np.matches_track(track));
                            let next_id = track.effective_play_id().to_string();
                            let later_id = next_id.clone();
                            let track_snapshot = track.clone();

                            let open_artist: ClickCallback =
                                Box::new(cx.listener(move |this, _ev, _window, cx| {
                                    if let Some(t) = this.library_songs.get(song_idx).cloned() {
                                        this.open_track_artist(&t, cx);
                                    }
                                }));
                            let open_album: ClickCallback =
                                Box::new(cx.listener(move |this, _ev, _window, cx| {
                                    if let Some(t) = this.library_songs.get(song_idx).cloned() {
                                        this.open_track_album(&t, cx);
                                    }
                                }));

                            rows.push(track_row(
                                "libsong",
                                vis_idx,
                                &track_snapshot,
                                art_path,
                                is_current,
                                is_playing,
                                show_album_col,
                                false,
                                cx.listener(move |this, _ev, _window, _cx| {
                                    this.play_filtered_library_songs(Some(vis_idx), None);
                                }),
                                cx.listener(move |this, _ev, _window, cx| {
                                    let _ = this
                                        .cmd_tx
                                        .send(BackendCommand::PlayNext(next_id.clone()));
                                    this.set_notification("Playing next", false, cx);
                                }),
                                cx.listener(move |this, _ev, _window, cx| {
                                    let _ = this
                                        .cmd_tx
                                        .send(BackendCommand::PlayLater(later_id.clone()));
                                    this.set_notification("Added to end of queue", false, cx);
                                }),
                                None,
                                Some(open_artist),
                                Some(open_album),
                            ));
                        }
                        rows
                    }),
                )
                .size_full()
                .track_scroll(&app.songs_scroll_handle),
            ),
        )
        .into_any_element()
}

fn render_library_albums_view(
    app: &mut AppleMusicApp,
    main_width: Pixels,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if !app.is_authorized && app.library_albums.is_empty() {
        return empty_state("Sign in with Apple Music to view your albums.");
    }
    let count = app.filtered_album_indices.len();
    if count == 0 {
        return empty_state(if app.library_albums.is_empty() {
            "Loading your albums…"
        } else {
            "No albums match your filter."
        });
    }

    let cols = (((f32::from(main_width) - 48.0).max(180.0)) / 184.0)
        .floor()
        .max(1.0) as usize;
    let row_count = count.div_ceil(cols);

    let (active_sort, sort_asc) = app.album_sort;
    let sort_options = [
        (AlbumSortField::Default, "Added"),
        (AlbumSortField::Title, "Title"),
        (AlbumSortField::Artist, "Artist"),
        (AlbumSortField::Year, "Year"),
    ];

    let mut sort_pills = div().flex().items_center().gap_1();
    for (idx, (field, label)) in sort_options.into_iter().enumerate() {
        let is_active = active_sort == field;
        let text = if is_active && field != AlbumSortField::Default {
            format!("{label} {}", if sort_asc { "↑" } else { "↓" })
        } else {
            label.to_string()
        };
        sort_pills = sort_pills.child(sort_pill_btn(
            ("album-sort", idx),
            text,
            is_active,
            cx.listener(move |this, _ev, _window, cx| {
                this.set_album_sort(field, cx);
            }),
        ));
    }

    div()
        .flex_1()
        .min_h_0()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .child(format!("{count} albums")),
                )
                .child(sort_pills),
        )
        .child(
            div().flex_1().min_h_0().child(
                uniform_list(
                    "lib-albums-grid",
                    row_count,
                    cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for row_idx in range {
                            let start = row_idx * cols;
                            let end = (start + cols).min(this.filtered_album_indices.len());
                            let mut row = div().w_full().h(px(236.)).flex().items_start().gap_3();
                            for vis_i in start..end {
                                if let Some(&alb_idx) = this.filtered_album_indices.get(vis_i)
                                    && let Some(album) = this.library_albums.get(alb_idx).cloned()
                                {
                                    row = row.child(render_album_card(
                                        this, "lib-alb", vis_i, &album, cx,
                                    ));
                                }
                            }
                            rows.push(row.into_any_element());
                        }
                        rows
                    }),
                )
                .size_full()
                .track_scroll(&app.albums_scroll_handle),
            ),
        )
        .into_any_element()
}

fn render_library_artists_view(
    app: &mut AppleMusicApp,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if !app.is_authorized && app.library_artists.is_empty() {
        return empty_state("Sign in with Apple Music to view your artists.");
    }
    let count = app.filtered_artist_indices.len();
    if count == 0 {
        return empty_state(if app.library_artists.is_empty() {
            "Loading your artists…"
        } else {
            "No artists match your filter."
        });
    }

    div()
        .flex_1()
        .min_h_0()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_size(px(12.))
                .text_color(c(TEXT_SECONDARY))
                .child(format!("{count} artists")),
        )
        .child(
            div().flex_1().min_h_0().child(
                uniform_list(
                    "lib-artists-list",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for vis_i in range {
                            let Some(&art_idx) = this.filtered_artist_indices.get(vis_i) else {
                                continue;
                            };
                            let Some(artist) = this.library_artists.get(art_idx) else {
                                continue;
                            };
                            let name = artist.name.clone();
                            let art_path = this.artwork_for(artist.artwork_url.as_deref(), 128);
                            rows.push(
                                div()
                                    .id(("lib-artist", vis_i))
                                    .w_full()
                                    .h(px(54.))
                                    .px_3()
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        if let Some(a) = this.library_artists.get(art_idx).cloned()
                                        {
                                            let target_id = a.catalog_id.unwrap_or(a.id);
                                            let is_lib = target_id.starts_with("r.");
                                            this.open_artist(target_id, is_lib, a.name, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(artwork_view(art_path, 38.0, 19.0))
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(14.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(c(TEXT_PRIMARY))
                                                    .child(name),
                                            ),
                                    )
                                    .child(icon(Icon::ChevronRight, 15.0, c(TEXT_MUTED)))
                                    .into_any_element(),
                            );
                        }
                        rows
                    }),
                )
                .size_full()
                .track_scroll(&app.artists_scroll_handle),
            ),
        )
        .into_any_element()
}

fn render_detail_view(
    app: &mut AppleMusicApp,
    key: &DetailKey,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let req_key = key.request_id();
    let Some(detail) = app.details_cache.get(&req_key).cloned() else {
        return empty_state("Loading details…");
    };

    match &*detail {
        DetailContent::Album { album, tracks } => {
            let art_path = app.artwork_for(album.artwork_url.as_deref(), 300);
            let mut extra_meta = Vec::new();
            if let Some(date_str) = album
                .release_date
                .as_deref()
                .map(format_release_date)
                .filter(|s| !s.is_empty())
                .or_else(|| album.release_year.clone())
            {
                extra_meta.push(date_str);
            }
            if let Some(g) = &album.genre {
                extra_meta.push(g.clone());
            }

            let total_secs: f64 = tracks.iter().map(|t| t.duration_secs()).sum();
            let track_word = if tracks.len() == 1 { "song" } else { "songs" };
            let summary_text = format!(
                "{} {track_word} · {}",
                tracks.len(),
                format_duration_secs(total_secs)
            );

            let album_id_play = album.id.clone();
            let album_id_shuf = album.id.clone();
            let add_lib_id = album
                .catalog_id
                .clone()
                .unwrap_or_else(|| album.id.clone());
            let in_library = album.is_library
                || app.library_catalog_album_ids.contains(&album.id)
                || album
                    .catalog_id
                    .as_ref()
                    .is_some_and(|cid| app.library_catalog_album_ids.contains(cid));

            let artist_name_btn = album.artist.clone();
            let artist_id_nav = album.artist_id.clone();

            let mut actions = div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    pill_button_icon("detail-alb-play", Icon::Play, "Play", true).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            this.play_container(
                                ContainerKind::Album,
                                album_id_play.clone(),
                                None,
                            );
                        }),
                    ),
                )
                .child(
                    pill_button_icon("detail-alb-shuf", Icon::Shuffle, "Shuffle", false).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            this.play_container(
                                ContainerKind::Album,
                                album_id_shuf.clone(),
                                Some(true),
                            );
                        }),
                    ),
                );

            if in_library {
                actions = actions.child(
                    div()
                        .px_3()
                        .py(px(6.))
                        .rounded(px(8.))
                        .bg(c(BG_SURFACE))
                        .border_1()
                        .border_color(c(BORDER))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(ACCENT))
                        .child(icon(Icon::Check, 14.0, c(ACCENT)))
                        .child("In Library"),
                );
            } else if app.is_authorized {
                actions = actions.child(
                    pill_button_icon("detail-alb-add", Icon::Plus, "Add to Library", false)
                        .on_click(cx.listener(move |this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                                kind: LibraryItemKind::Albums,
                                id: add_lib_id.clone(),
                            });
                        })),
                );
            }

            let mut meta_line = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_1p5()
                .text_size(px(13.))
                .text_color(c(TEXT_SECONDARY));

            if !artist_name_btn.is_empty() {
                let aname_display = artist_name_btn.clone();
                meta_line = meta_line.child(
                    div()
                        .id("detail-alb-artist")
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(TEXT_PRIMARY))
                        .hover(|s| s.text_color(c(ACCENT)))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            if let Some(aid) = artist_id_nav.clone() {
                                let is_lib = aid.starts_with("r.");
                                this.open_artist(aid, is_lib, artist_name_btn.clone(), cx);
                            } else if let Some(found) = this
                                .library_artists
                                .iter()
                                .find(|a| a.name.eq_ignore_ascii_case(&artist_name_btn))
                                .cloned()
                            {
                                let target_id = found.catalog_id.unwrap_or(found.id);
                                let is_lib = target_id.starts_with("r.");
                                this.open_artist(target_id, is_lib, found.name, cx);
                            } else {
                                this.search_query = artist_name_btn.clone();
                                this.trigger_catalog_search(cx);
                            }
                        }))
                        .child(aname_display),
                );
            }
            for part in extra_meta {
                meta_line = meta_line
                    .child(div().text_color(c(TEXT_MUTED)).child("·"))
                    .child(part);
            }
            meta_line = meta_line
                .child(div().text_color(c(TEXT_MUTED)).child("·"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(c(TEXT_MUTED))
                        .child(icon(Icon::Clock, 12.0, c(TEXT_MUTED)))
                        .child(summary_text),
                );

            let hero = div()
                .p_5()
                .flex()
                .items_end()
                .gap_5()
                .border_b_1()
                .border_color(c(BORDER))
                .child(artwork_view(art_path, 176.0, 10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(ACCENT))
                                .child("ALBUM"),
                        )
                        .child(
                            div()
                                .text_size(px(24.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(TEXT_PRIMARY))
                                .truncate()
                                .child(album.name.clone()),
                        )
                        .child(meta_line)
                        .when_some(album.editorial_notes.clone(), |el, notes| {
                            el.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(TEXT_MUTED))
                                    .line_clamp(2)
                                    .child(notes),
                            )
                        })
                        .child(div().pt_1().child(actions)),
                );

            let track_count = tracks.len();
            let req_key_for_list = req_key.clone();
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(hero)
                .child(
                    div().flex_1().min_h_0().p_4().child(
                        uniform_list(
                            SharedString::from(format!("detail-album-tracks-{req_key}")),
                            track_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let Some(detail_arc) =
                                    this.details_cache.get(&req_key_for_list).cloned()
                                else {
                                    return Vec::new();
                                };
                                let DetailContent::Album { tracks, .. } = &*detail_arc else {
                                    return Vec::new();
                                };
                                let tracks_arc: Arc<[Track]> = Arc::from(tracks.as_slice());
                                render_detail_track_range(this, "dalb", tracks_arc, range, false, cx)
                            }),
                        )
                        .size_full()
                        .track_scroll(&app.detail_scroll_handle),
                    ),
                )
                .into_any_element()
        }
        DetailContent::Playlist { playlist, tracks } => {
            let art_path = app.artwork_for(playlist.artwork_url.as_deref(), 300);
            let pl_id_play = playlist.id.clone();
            let pl_id_shuf = playlist.id.clone();
            let pl_id_lib = playlist.id.clone();
            let show_add = app.is_authorized && !playlist.is_library;

            let total_secs: f64 = tracks.iter().map(|t| t.duration_secs()).sum();
            let track_word = if tracks.len() == 1 { "song" } else { "songs" };
            let summary_text = format!(
                "{} {track_word} · {}",
                tracks.len(),
                format_duration_secs(total_secs)
            );

            let mut actions = div()
                .flex()
                .items_center()
                .gap_2p5()
                .child(
                    pill_button_icon("detail-pl-play", Icon::Play, "Play", true).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            this.play_container(
                                ContainerKind::Playlist,
                                pl_id_play.clone(),
                                None,
                            );
                        }),
                    ),
                )
                .child(
                    pill_button_icon("detail-pl-shuf", Icon::Shuffle, "Shuffle", false).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            this.play_container(
                                ContainerKind::Playlist,
                                pl_id_shuf.clone(),
                                Some(true),
                            );
                        }),
                    ),
                );

            if show_add {
                actions = actions.child(
                    pill_button_icon("detail-pl-add", Icon::Plus, "Add to Library", false)
                        .on_click(cx.listener(move |this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                                kind: LibraryItemKind::Playlists,
                                id: pl_id_lib.clone(),
                            });
                        })),
                );
            }

            let meta_row = div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_1p5()
                .text_size(px(13.))
                .text_color(c(TEXT_SECONDARY))
                .when_some(playlist.curator.clone(), |el, cur| {
                    el.child(cur)
                        .child(div().text_color(c(TEXT_MUTED)).child("·"))
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .text_color(c(TEXT_MUTED))
                        .child(icon(Icon::Clock, 12.0, c(TEXT_MUTED)))
                        .child(summary_text),
                );

            let hero = div()
                .p_5()
                .flex()
                .items_end()
                .gap_5()
                .border_b_1()
                .border_color(c(BORDER))
                .child(artwork_view(art_path, 176.0, 10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c(ACCENT))
                                .child("PLAYLIST"),
                        )
                        .child(
                            div()
                                .text_size(px(24.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(TEXT_PRIMARY))
                                .truncate()
                                .child(playlist.name.clone()),
                        )
                        .child(meta_row)
                        .when_some(playlist.description.clone(), |el, desc| {
                            el.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(c(TEXT_MUTED))
                                    .line_clamp(2)
                                    .child(desc),
                            )
                        })
                        .child(div().pt_1().child(actions)),
                );

            let track_count = tracks.len();
            let req_key_for_list = req_key.clone();
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(hero)
                .child(
                    div().flex_1().min_h_0().p_4().child(
                        uniform_list(
                            SharedString::from(format!("detail-playlist-tracks-{req_key}")),
                            track_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let Some(detail_arc) =
                                    this.details_cache.get(&req_key_for_list).cloned()
                                else {
                                    return Vec::new();
                                };
                                let DetailContent::Playlist { tracks, .. } = &*detail_arc else {
                                    return Vec::new();
                                };
                                let tracks_arc: Arc<[Track]> = Arc::from(tracks.as_slice());
                                render_detail_track_range(
                                    this,
                                    "dpl",
                                    tracks_arc,
                                    range,
                                    show_album_col,
                                    cx,
                                )
                            }),
                        )
                        .size_full()
                        .track_scroll(&app.detail_scroll_handle),
                    ),
                )
                .into_any_element()
        }
        DetailContent::Artist {
            artist,
            top_songs,
            albums,
        } => {
            let art_path = app.artwork_for(artist.artwork_url.as_deref(), 300);
            let top_songs_arc: Arc<[Track]> = Arc::from(top_songs.as_slice());
            let top_play = Arc::clone(&top_songs_arc);
            let top_shuf = Arc::clone(&top_songs_arc);

            let mut info_col = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(c(ACCENT))
                        .child("ARTIST"),
                )
                .child(
                    div()
                        .text_size(px(26.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(TEXT_PRIMARY))
                        .truncate()
                        .child(artist.name.clone()),
                );

            if !top_songs.is_empty() {
                info_col = info_col.child(
                    div()
                        .pt_1()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(
                            pill_button_icon("detail-art-play", Icon::Play, "Play Top Songs", true)
                                .on_click(cx.listener(move |this, _ev, _window, _cx| {
                                    this.play_track_list(&top_play, 0, None);
                                })),
                        )
                        .child(
                            pill_button_icon("detail-art-shuf", Icon::Shuffle, "Shuffle", false)
                                .on_click(cx.listener(move |this, _ev, _window, _cx| {
                                    this.play_track_list(&top_shuf, 0, Some(true));
                                })),
                        ),
                );
            }

            let mut scroll = div()
                .id(SharedString::from(format!("detail-artist-scroll-{req_key}")))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p_5()
                .flex()
                .flex_col()
                .gap_6()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_5()
                        .pb_4()
                        .border_b_1()
                        .border_color(c(BORDER))
                        .child(artwork_view(art_path, 128.0, 64.0))
                        .child(info_col),
                );

            if !top_songs.is_empty() {
                scroll = scroll.child(section_block(
                    "Top Songs",
                    render_static_track_list(
                        app,
                        "dart-song",
                        top_songs_arc,
                        show_album_col,
                        cx,
                    ),
                ));
            }
            if !albums.is_empty() {
                let mut shelf = div().flex().flex_wrap().gap_3();
                for (i, album) in albums.iter().enumerate() {
                    shelf = shelf.child(render_album_card(app, "dart-alb", i, album, cx));
                }
                scroll = scroll.child(section_block("Albums", shelf));
            }
            if top_songs.is_empty() && albums.is_empty() {
                scroll = scroll.child(empty_state(
                    "No songs or albums available for this artist.",
                ));
            }

            scroll.into_any_element()
        }
    }
}

fn render_detail_track_range(
    app: &mut AppleMusicApp,
    prefix: &str,
    tracks: Arc<[Track]>,
    range: std::ops::Range<usize>,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> Vec<AnyElement> {
    let now_playing = app.playback.now_playing.clone();
    let is_playing = app.playback.state.is_playing();
    let can_add = app.is_authorized;
    let mut rows = Vec::with_capacity(range.len());

    for idx in range {
        let Some(track) = tracks.get(idx) else {
            continue;
        };
        let art_path = if show_album_col {
            app.artwork_for(track.artwork_url.as_deref(), 128)
        } else {
            None
        };
        let is_current = now_playing
            .as_ref()
            .is_some_and(|np| np.matches_track(track));
        let next_id = track.effective_play_id().to_string();
        let later_id = next_id.clone();

        let in_library = track.is_library
            || track
                .effective_catalog_id()
                .is_some_and(|cid| app.library_catalog_song_ids.contains(cid));
        let add_id = track
            .effective_catalog_id()
            .filter(|_| can_add && !in_library)
            .map(str::to_string);

        let add_cb: Option<ClickCallback> = add_id.map(|cid| {
            Box::new(cx.listener(move |this, _ev, _window, _cx| {
                let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                    kind: LibraryItemKind::Songs,
                    id: cid.clone(),
                });
            })) as ClickCallback
        });

        let tracks_for_play = Arc::clone(&tracks);
        let tracks_for_art = Arc::clone(&tracks);
        let tracks_for_alb = Arc::clone(&tracks);

        let open_artist: ClickCallback = Box::new(cx.listener(move |this, _ev, _window, cx| {
            if let Some(t) = tracks_for_art.get(idx) {
                this.open_track_artist(t, cx);
            }
        }));
        let open_album: ClickCallback = Box::new(cx.listener(move |this, _ev, _window, cx| {
            if let Some(t) = tracks_for_alb.get(idx) {
                this.open_track_album(t, cx);
            }
        }));

        rows.push(track_row(
            prefix,
            idx,
            track,
            art_path,
            is_current,
            is_playing,
            show_album_col,
            in_library,
            cx.listener(move |this, _ev, _window, _cx| {
                this.play_track_list(&tracks_for_play, idx, None);
            }),
            cx.listener(move |this, _ev, _window, cx| {
                let _ = this
                    .cmd_tx
                    .send(BackendCommand::PlayNext(next_id.clone()));
                this.set_notification("Playing next", false, cx);
            }),
            cx.listener(move |this, _ev, _window, cx| {
                let _ = this
                    .cmd_tx
                    .send(BackendCommand::PlayLater(later_id.clone()));
                this.set_notification("Added to end of queue", false, cx);
            }),
            add_cb,
            Some(open_artist),
            Some(open_album),
        ));
    }

    rows
}

fn render_static_track_list(
    app: &mut AppleMusicApp,
    prefix: &str,
    tracks: Arc<[Track]>,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let len = tracks.len();
    let items = render_detail_track_range(app, prefix, tracks, 0..len, show_album_col, cx);
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .children(items)
        .into_any_element()
}

fn render_album_card(
    app: &mut AppleMusicApp,
    prefix: &'static str,
    idx: usize,
    album: &Album,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    render_album_card_dyn(app, prefix, idx, album, cx)
}

fn render_album_card_dyn(
    app: &mut AppleMusicApp,
    prefix: &str,
    idx: usize,
    album: &Album,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let art_path = app.artwork_for(album.artwork_url.as_deref(), 300);
    let subtitle = match &album.release_year {
        Some(year) if !album.artist.is_empty() => format!("{} · {}", album.artist, year),
        _ => album.artist.clone(),
    };
    let aid = album.id.clone();
    let aid_play = album.id.clone();
    let aname = album.name.clone();
    let is_lib = album.is_library;
    let on_play: ClickCallback = Box::new(cx.listener(move |this, _ev, _window, _cx| {
        this.play_container(ContainerKind::Album, aid_play.clone(), None);
    }));

    media_card(
        (SharedString::from(prefix.to_string()), idx),
        art_path,
        album.name.clone(),
        subtitle,
        cx.listener(move |this, _ev, _window, cx| {
            this.open_album(aid.clone(), is_lib, aname.clone(), cx);
        }),
        Some(on_play),
    )
}

fn render_release_card(
    app: &mut AppleMusicApp,
    prefix: &str,
    idx: usize,
    album: &Album,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let art_path = app.artwork_for(album.artwork_url.as_deref(), 300);
    let date_label = album
        .release_date
        .as_deref()
        .map(format_release_date)
        .filter(|s| !s.is_empty())
        .or_else(|| album.release_year.clone())
        .unwrap_or_default();
    let meta = match (date_label.is_empty(), album.is_single) {
        (false, true) => format!("{date_label} · Single"),
        (false, false) => date_label,
        (true, true) => "Single".to_string(),
        (true, false) => String::new(),
    };

    let aid = album.id.clone();
    let aid_play = album.id.clone();
    let aname = album.name.clone();
    let is_lib = album.is_library;
    let group_name: SharedString = format!("rel-grp-{prefix}-{idx}").into();

    let mut text_col = div()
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
                .child(album.name.clone()),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(c(TEXT_SECONDARY))
                .truncate()
                .child(album.artist.clone()),
        );

    if !meta.is_empty() {
        text_col = text_col.child(
            div()
                .text_size(px(11.))
                .text_color(c(TEXT_MUTED))
                .truncate()
                .child(meta),
        );
    }

    let cover = div()
        .relative()
        .w(px(156.))
        .h(px(156.))
        .child(artwork_view(art_path, 156.0, 8.0))
        .child(
            div()
                .id((SharedString::from(format!("{prefix}-play")), idx))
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
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    cx.stop_propagation();
                    this.play_container(ContainerKind::Album, aid_play.clone(), None);
                }))
                .child(icon(Icon::Play, 15.0, c(TEXT_PRIMARY))),
        );

    div()
        .id((SharedString::from(prefix.to_string()), idx))
        .group(group_name)
        .w(px(172.))
        .p_2()
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
        .flex()
        .flex_col()
        .gap_2()
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            this.open_album(aid.clone(), is_lib, aname.clone(), cx);
        }))
        .child(cover)
        .child(text_col)
        .into_any_element()
}

fn render_playlist_card(
    app: &mut AppleMusicApp,
    prefix: &'static str,
    idx: usize,
    pl: &Playlist,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    render_playlist_card_dyn(app, prefix, idx, pl, cx)
}

fn render_playlist_card_dyn(
    app: &mut AppleMusicApp,
    prefix: &str,
    idx: usize,
    pl: &Playlist,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let art_path = app.artwork_for(pl.artwork_url.as_deref(), 300);
    let subtitle = pl
        .curator
        .clone()
        .unwrap_or_else(|| "Playlist".to_string());
    let pid = pl.id.clone();
    let pid_play = pl.id.clone();
    let pname = pl.name.clone();
    let is_lib = pl.is_library;
    let on_play: ClickCallback = Box::new(cx.listener(move |this, _ev, _window, _cx| {
        this.play_container(ContainerKind::Playlist, pid_play.clone(), None);
    }));

    media_card(
        (SharedString::from(prefix.to_string()), idx),
        art_path,
        pl.name.clone(),
        subtitle,
        cx.listener(move |this, _ev, _window, cx| {
            this.open_playlist(pid.clone(), is_lib, pname.clone(), cx);
        }),
        Some(on_play),
    )
}

fn sort_pill_btn(
    id: (&'static str, usize),
    label: String,
    active: bool,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .px_2p5()
        .py(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .bg(if active { c(ACCENT_SOFT) } else { c(BG_SURFACE) })
        .border_1()
        .border_color(if active { c(ACCENT) } else { c(BORDER) })
        .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(11.))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(if active { c(ACCENT) } else { c(TEXT_SECONDARY) })
        .on_click(on_click)
        .child(label)
}

fn search_error_banner(err: &str) -> AnyElement {
    div()
        .px_4()
        .py_3()
        .rounded(px(10.))
        .bg(c(BG_SURFACE))
        .border_1()
        .border_color(c(STATUS_ERROR))
        .text_size(px(12.))
        .text_color(c(TEXT_PRIMARY))
        .child(format!("Catalog search failed: {err}"))
        .into_any_element()
}

fn section_block(title: &'static str, body: impl IntoElement) -> impl IntoElement {
    section_block_owned(title.to_string(), body)
}

fn section_block_owned(title: String, body: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c(TEXT_PRIMARY))
                .child(title),
        )
        .child(body)
}

fn empty_state(msg: &str) -> AnyElement {
    div()
        .flex_1()
        .p_8()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(14.))
        .text_color(c(TEXT_MUTED))
        .child(msg.to_string())
        .into_any_element()
}
