use gpui::prelude::*;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, uniform_list,
};

use crate::model::{
    Album, BackendCommand, ContainerKind, DetailContent, LibraryItemKind, Playlist, Track,
    format_release_date,
};
use crate::ui::components::{artwork_view, media_card, pill_button, pill_button_icon, track_row};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, BG_ELEVATED, BG_SURFACE, BG_SURFACE_HOVER, BG_WINDOW, BORDER, STATUS_ERROR,
    STATUS_READY, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{AppleMusicApp, DetailKey, FocusedInput, NavRoute};

pub fn render_main_area(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let header = render_top_bar(app, cx);
    let content = match app.active_route.clone() {
        NavRoute::Home => render_home_view(app, cx),
        NavRoute::NewReleases => render_new_releases_view(app, cx),
        NavRoute::Charts => render_charts_view(app, cx),
        NavRoute::Search => render_search_view(app, cx),
        NavRoute::LibrarySongs => render_library_songs_view(app, cx),
        NavRoute::LibraryAlbums => render_library_albums_view(app, cx),
        NavRoute::LibraryArtists => render_library_artists_view(app, cx),
        NavRoute::Detail(key) => render_detail_view(app, &key, cx),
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
                        .text_color(c(TEXT_PRIMARY))
                        .truncate()
                        .child(title),
                ),
        );

    let mut right = div().flex().items_center().gap_2p5();

    if let Some((msg, is_err, _)) = &app.notification {
        right = right.child(
            div()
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
                .text_size(px(12.))
                .text_color(c(TEXT_PRIMARY))
                .max_w(px(360.))
                .truncate()
                .child(msg.clone()),
        );
    }

    if show_filter {
        let filter_focused = app.focused_input == FocusedInput::LibraryFilter;
        let empty = app.library_filter.is_empty();
        let text = if empty {
            "Filter library…".to_string()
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
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(if empty {
                            c(TEXT_MUTED)
                        } else {
                            c(TEXT_PRIMARY)
                        })
                        .child(text),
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
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                cx.stop_propagation();
                                this.library_filter.clear();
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
                    let _ = this.cmd_tx.send(BackendCommand::FetchNewReleases);
                    this.set_notification("Refreshing New Releases…", false, cx);
                })),
        );
    }

    row = row.child(right);
    row.into_any_element()
}

fn render_home_view(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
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
    }

    let recent_albums = app.home.recently_played_albums.clone();
    let recent_playlists = app.home.recently_played_playlists.clone();
    let recent_tracks = app.home.recently_played_tracks.clone();
    let recs = app.home.recommendations.clone();

    if !recent_albums.is_empty() || !recent_playlists.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in recent_albums.iter().enumerate() {
            shelf = shelf.child(render_album_card(app, "home-rec-alb", i, album, cx));
        }
        for (i, pl) in recent_playlists.iter().enumerate() {
            shelf = shelf.child(render_playlist_card(app, "home-rec-pl", i, pl, cx));
        }
        scroll = scroll.child(section_block("Recently Played", shelf));
    }

    if !recent_tracks.is_empty() {
        scroll = scroll.child(section_block(
            "Recent Tracks",
            render_static_track_list(app, "home-recent-trk", &recent_tracks, true, cx),
        ));
    }

    for (g_idx, group) in recs.into_iter().enumerate() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in group.albums.iter().enumerate() {
            let prefix = format!("rec-{g_idx}-alb");
            shelf = shelf.child(render_album_card_dyn(app, &prefix, i, album, cx));
        }
        for (i, pl) in group.playlists.iter().enumerate() {
            let prefix = format!("rec-{g_idx}-pl");
            shelf = shelf.child(render_playlist_card_dyn(app, &prefix, i, pl, cx));
        }
        scroll = scroll.child(section_block_owned(group.title, shelf));
    }

    // Always render Top Charts at the bottom of Home if signed out or home feed is sparse.
    let chart_albums = app.charts.albums.clone();
    let chart_songs = app.charts.songs.clone();
    if !chart_albums.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in chart_albums.iter().take(12).enumerate() {
            shelf = shelf.child(render_album_card(app, "home-chart-alb", i, album, cx));
        }
        scroll = scroll.child(section_block("Top Albums", shelf));
    }
    if !chart_songs.is_empty() {
        let top10: Vec<Track> = chart_songs.into_iter().take(10).collect();
        scroll = scroll.child(section_block(
            "Top Songs",
            render_static_track_list(app, "home-chart-trk", &top10, true, cx),
        ));
    }

    scroll.into_any_element()
}

fn render_new_releases_view(
    app: &mut AppleMusicApp,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let feed = app.new_releases.clone();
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

        let mut chart_albums = app.charts.albums.clone();
        if !chart_albums.is_empty() {
            chart_albums.sort_by(|a, b| {
                let b_key = b
                    .release_date
                    .as_deref()
                    .or(b.release_year.as_deref())
                    .unwrap_or("");
                let a_key = a
                    .release_date
                    .as_deref()
                    .or(a.release_year.as_deref())
                    .unwrap_or("");
                b_key.cmp(a_key)
            });
            let mut shelf = div().flex().flex_wrap().gap_3();
            for (i, album) in chart_albums.iter().enumerate() {
                shelf = shelf.child(render_release_card(app, "nr-guest-alb", i, album, cx));
            }
            scroll = scroll.child(section_block("Recent Chart Albums", shelf));
        }

        return scroll.into_any_element();
    }

    if feed.is_empty() {
        return empty_state("Loading New Releases from artists you listen to…");
    }

    if let Some(mix) = feed.new_music_mix {
        let art_path = app.artwork_for(mix.artwork_url.as_deref(), 300);
        let subtitle = mix
            .description
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Fresh tracks from artists you listen to, updated weekly.".to_string());
        let pl_id_play = mix.id.clone();
        let pl_id_open = mix.id.clone();
        let pl_name = mix.name.clone();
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
                                .text_color(c(ACCENT))
                                .child("MADE FOR YOU"),
                        )
                        .child(
                            div()
                                .text_size(px(18.))
                                .text_color(c(TEXT_PRIMARY))
                                .truncate()
                                .child(mix.name),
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
                                        false,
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

    for (g_idx, group) in feed.extra_shelves.into_iter().enumerate() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        let alb_prefix = format!("nr-extra-{g_idx}-alb");
        let pl_prefix = format!("nr-extra-{g_idx}-pl");
        for (i, album) in group.albums.iter().enumerate() {
            shelf = shelf.child(render_release_card(app, &alb_prefix, i, album, cx));
        }
        for (i, pl) in group.playlists.iter().enumerate() {
            shelf = shelf.child(render_playlist_card_dyn(app, &pl_prefix, i, pl, cx));
        }
        scroll = scroll.child(section_block_owned(group.title, shelf));
    }

    scroll.into_any_element()
}

fn render_charts_view(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let songs = app.charts.songs.clone();
    let albums = app.charts.albums.clone();
    let playlists = app.charts.playlists.clone();

    if songs.is_empty() && albums.is_empty() {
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

    if !songs.is_empty() {
        scroll = scroll.child(section_block(
            "Top Songs",
            render_static_track_list(app, "charts-song", &songs, true, cx),
        ));
    }

    if !albums.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, album) in albums.iter().enumerate() {
            shelf = shelf.child(render_album_card(app, "charts-alb", i, album, cx));
        }
        scroll = scroll.child(section_block("Top Albums", shelf));
    }

    if !playlists.is_empty() {
        let mut shelf = div().flex().flex_wrap().gap_3();
        for (i, pl) in playlists.iter().enumerate() {
            shelf = shelf.child(render_playlist_card(app, "charts-pl", i, pl, cx));
        }
        scroll = scroll.child(section_block("Top Playlists", shelf));
    }

    scroll.into_any_element()
}

fn render_search_view(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    if app.search_loading {
        return empty_state("Searching Apple Music catalog…");
    }

    let Some(res) = app.search_results.clone() else {
        return empty_state("Press / or click the search bar on the left, type an artist, album, or song, and press Enter.");
    };

    if res.songs.is_empty()
        && res.albums.is_empty()
        && res.artists.is_empty()
        && res.playlists.is_empty()
    {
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

    if !res.songs.is_empty() {
        scroll = scroll.child(section_block(
            "Songs",
            render_static_track_list(app, "search-song", &res.songs, true, cx),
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

    let shuffle_btn = pill_button_icon("lib-songs-shuffle", Icon::Shuffle, "Shuffle All", true)
        .on_click(cx.listener(|this, _ev, _window, _cx| {
            let tracks: Vec<Track> = this
                .filtered_song_indices
                .iter()
                .filter_map(|&idx| this.library_songs.get(idx).cloned())
                .collect();
            this.play_track_list(&tracks, 0, true);
        }),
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
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .child(format!("{count} songs")),
                )
                .child(shuffle_btn),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "library-songs-list",
                        count,
                        cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                            let current_play_id = this
                                .playback
                                .now_playing
                                .as_ref()
                                .map(|t| t.effective_play_id().to_string());
                            let mut rows = Vec::with_capacity(range.len());

                            for vis_idx in range {
                                let Some(&song_idx) = this.filtered_song_indices.get(vis_idx) else {
                                    continue;
                                };
                                let Some(track) = this.library_songs.get(song_idx).cloned() else {
                                    continue;
                                };
                                let art_path =
                                    this.artwork_for(track.artwork_url.as_deref(), 128);
                                let is_current = current_play_id.as_deref()
                                    == Some(track.effective_play_id());
                                let next_id = track.effective_play_id().to_string();

                                rows.push(track_row(
                                    "libsong",
                                    vis_idx,
                                    &track,
                                    art_path,
                                    is_current,
                                    true,
                                    false,
                                    cx.listener(move |this, _ev, _window, _cx| {
                                        let queue_tracks: Vec<Track> = this
                                            .filtered_song_indices
                                            .iter()
                                            .filter_map(|&i| this.library_songs.get(i).cloned())
                                            .collect();
                                        this.play_track_list(&queue_tracks, vis_idx, false);
                                    }),
                                    cx.listener(move |this, _ev, _window, cx| {
                                        let _ = this
                                            .cmd_tx
                                            .send(BackendCommand::PlayNext(next_id.clone()));
                                        this.set_notification("Playing next", false, cx);
                                    }),
                                    None,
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
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if !app.is_authorized && app.library_albums.is_empty() {
        return empty_state("Sign in with Apple Music to view your albums.");
    }
    let indices = app.filtered_album_indices.clone();
    if indices.is_empty() {
        return empty_state(if app.library_albums.is_empty() {
            "Loading your albums…"
        } else {
            "No albums match your filter."
        });
    }

    let albums: Vec<Album> = indices
        .into_iter()
        .filter_map(|i| app.library_albums.get(i).cloned())
        .collect();

    let mut grid = div().flex().flex_wrap().gap_3();
    for (i, album) in albums.iter().enumerate() {
        grid = grid.child(render_album_card(app, "lib-alb", i, album, cx));
    }

    div()
        .id("lib-albums-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_5()
        .child(grid)
        .into_any_element()
}

fn render_library_artists_view(
    app: &mut AppleMusicApp,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if !app.is_authorized && app.library_artists.is_empty() {
        return empty_state("Sign in with Apple Music to view your artists.");
    }
    let indices = app.filtered_artist_indices.clone();
    if indices.is_empty() {
        return empty_state(if app.library_artists.is_empty() {
            "Loading your artists…"
        } else {
            "No artists match your filter."
        });
    }

    let artists: Vec<_> = indices
        .into_iter()
        .filter_map(|i| app.library_artists.get(i).cloned())
        .collect();

    let mut list = div()
        .id("lib-artists-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_1p5();

    for (i, artist) in artists.into_iter().enumerate() {
        let aid = artist.id.clone();
        let aname = artist.name.clone();
        let is_lib = artist.is_library;
        let art_path = app.artwork_for(artist.artwork_url.as_deref(), 128);
        list = list.child(
            div()
                .id(("lib-artist", i))
                .h(px(48.))
                .px_3()
                .rounded(px(8.))
                .cursor_pointer()
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                .flex()
                .items_center()
                .gap_3()
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.open_artist(aid.clone(), is_lib, aname.clone(), cx);
                }))
                .child(artwork_view(art_path, 34.0, 17.0))
                .child(
                    div()
                        .text_size(px(14.))
                        .text_color(c(TEXT_PRIMARY))
                        .child(artist.name),
                ),
        );
    }

    list.into_any_element()
}

fn render_detail_view(
    app: &mut AppleMusicApp,
    key: &DetailKey,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let req_key = key.request_id();
    let Some(detail) = app.details_cache.get(&req_key).cloned() else {
        return empty_state("Loading details…");
    };

    match detail {
        DetailContent::Album { album, tracks } => {
            let art_path = app.artwork_for(album.artwork_url.as_deref(), 300);
            let mut meta_parts = vec![album.artist.clone()];
            if let Some(date_str) = album
                .release_date
                .as_deref()
                .map(format_release_date)
                .filter(|s| !s.is_empty())
                .or_else(|| album.release_year.clone())
            {
                meta_parts.push(date_str);
            }
            if let Some(g) = &album.genre {
                meta_parts.push(g.clone());
            }
            let album_id_play = album.id.clone();
            let album_id_shuf = album.id.clone();
            let album_id_lib = album.id.clone();
            let show_add = app.is_authorized && !album.is_library;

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
                                false,
                            );
                        }),
                    ),
                )
                .child(
                    pill_button_icon("detail-alb-shuf", Icon::Shuffle, "Shuffle", false).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            this.play_container(ContainerKind::Album, album_id_shuf.clone(), true);
                        }),
                    ),
                );

            if show_add {
                actions = actions.child(
                    pill_button_icon("detail-alb-add", Icon::Plus, "Library", false).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                                kind: LibraryItemKind::Albums,
                                id: album_id_lib.clone(),
                            });
                        }),
                    ),
                );
            }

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
                                .text_color(c(ACCENT))
                                .child("ALBUM"),
                        )
                        .child(
                            div()
                                .text_size(px(24.))
                                .text_color(c(TEXT_PRIMARY))
                                .truncate()
                                .child(album.name),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(c(TEXT_SECONDARY))
                                .child(meta_parts.join(" · ")),
                        )
                        .when_some(album.editorial_notes, |el, notes| {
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
                            "detail-album-tracks",
                            track_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let Some(DetailContent::Album { tracks, .. }) =
                                    this.details_cache.get(&req_key_for_list).cloned()
                                else {
                                    return Vec::new();
                                };
                                render_detail_track_range(
                                    this,
                                    "dalb",
                                    &tracks,
                                    range,
                                    false,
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
        DetailContent::Playlist { playlist, tracks } => {
            let art_path = app.artwork_for(playlist.artwork_url.as_deref(), 300);
            let pl_id_play = playlist.id.clone();
            let pl_id_shuf = playlist.id.clone();
            let pl_id_lib = playlist.id.clone();
            let show_add = app.is_authorized && !playlist.is_library;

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
                                false,
                            );
                        }),
                    ),
                )
                .child(
                    pill_button_icon("detail-pl-shuf", Icon::Shuffle, "Shuffle", false).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            this.play_container(ContainerKind::Playlist, pl_id_shuf.clone(), true);
                        }),
                    ),
                );

            if show_add {
                actions = actions.child(
                    pill_button_icon("detail-pl-add", Icon::Plus, "Library", false).on_click(
                        cx.listener(move |this, _ev, _window, _cx| {
                            let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                                kind: LibraryItemKind::Playlists,
                                id: pl_id_lib.clone(),
                            });
                        }),
                    ),
                );
            }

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
                                .text_color(c(ACCENT))
                                .child("PLAYLIST"),
                        )
                        .child(
                            div()
                                .text_size(px(24.))
                                .text_color(c(TEXT_PRIMARY))
                                .truncate()
                                .child(playlist.name),
                        )
                        .when_some(playlist.curator, |el, cur| {
                            el.child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(c(TEXT_SECONDARY))
                                    .child(cur),
                            )
                        })
                        .when_some(playlist.description, |el, desc| {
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
                            "detail-playlist-tracks",
                            track_count,
                            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                let Some(DetailContent::Playlist { tracks, .. }) =
                                    this.details_cache.get(&req_key_for_list).cloned()
                                else {
                                    return Vec::new();
                                };
                                render_detail_track_range(
                                    this,
                                    "dpl",
                                    &tracks,
                                    range,
                                    true,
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
            let mut scroll = div()
                .id("detail-artist-scroll")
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
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(c(ACCENT))
                                        .child("ARTIST"),
                                )
                                .child(
                                    div()
                                        .text_size(px(26.))
                                        .text_color(c(TEXT_PRIMARY))
                                        .child(artist.name),
                                ),
                        ),
                );

            if !top_songs.is_empty() {
                scroll = scroll.child(section_block(
                    "Top Songs",
                    render_static_track_list(app, "dart-song", &top_songs, true, cx),
                ));
            }
            if !albums.is_empty() {
                let mut shelf = div().flex().flex_wrap().gap_3();
                for (i, album) in albums.iter().enumerate() {
                    shelf = shelf.child(render_album_card(app, "dart-alb", i, album, cx));
                }
                scroll = scroll.child(section_block("Albums", shelf));
            }

            scroll.into_any_element()
        }
    }
}

fn render_detail_track_range(
    app: &mut AppleMusicApp,
    prefix: &str,
    tracks: &[Track],
    range: std::ops::Range<usize>,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> Vec<AnyElement> {
    let current_play_id = app
        .playback
        .now_playing
        .as_ref()
        .map(|t| t.effective_play_id().to_string());
    let can_add = app.is_authorized;
    let all_tracks = tracks.to_vec();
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
        let is_current = current_play_id.as_deref() == Some(track.effective_play_id());
        let next_id = track.effective_play_id().to_string();
        let add_id = track
            .effective_catalog_id()
            .filter(|_| can_add && !track.is_library)
            .map(str::to_string);
        let tracks_for_play = all_tracks.clone();

        let add_cb = add_id.map(|cid| {
            Box::new(cx.listener(move |this, _ev, _window, _cx| {
                let _ = this.cmd_tx.send(BackendCommand::AddToLibrary {
                    kind: LibraryItemKind::Songs,
                    id: cid.clone(),
                });
            })) as Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>
        });

        rows.push(track_row(
            prefix,
            idx,
            track,
            art_path,
            is_current,
            show_album_col,
            add_cb.is_some(),
            cx.listener(move |this, _ev, _window, _cx| {
                this.play_track_list(&tracks_for_play, idx, false);
            }),
            cx.listener(move |this, _ev, _window, cx| {
                let _ = this
                    .cmd_tx
                    .send(BackendCommand::PlayNext(next_id.clone()));
                this.set_notification("Playing next", false, cx);
            }),
            add_cb,
        ));
    }

    rows
}

fn render_static_track_list(
    app: &mut AppleMusicApp,
    prefix: &str,
    tracks: &[Track],
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let items = render_detail_track_range(app, prefix, tracks, 0..tracks.len(), show_album_col, cx);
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
    let aname = album.name.clone();
    let is_lib = album.is_library;
    media_card(
        (SharedString::from(prefix.to_string()), idx),
        art_path,
        album.name.clone(),
        subtitle,
        cx.listener(move |this, _ev, _window, cx| {
            this.open_album(aid.clone(), is_lib, aname.clone(), cx);
        }),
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
    let aname = album.name.clone();
    let is_lib = album.is_library;

    let mut text_col = div()
        .flex()
        .flex_col()
        .gap_0p5()
        .min_w_0()
        .child(
            div()
                .text_size(px(13.))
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

    div()
        .id((SharedString::from(prefix.to_string()), idx))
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
        .child(artwork_view(art_path, 156.0, 8.0))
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
    let pname = pl.name.clone();
    let is_lib = pl.is_library;
    media_card(
        (SharedString::from(prefix.to_string()), idx),
        art_path,
        pl.name.clone(),
        subtitle,
        cx.listener(move |this, _ev, _window, cx| {
            this.open_playlist(pid.clone(), is_lib, pname.clone(), cx);
        }),
    )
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
