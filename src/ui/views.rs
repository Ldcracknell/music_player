use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ListAlignment, ListState,
    ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, div, list, px, rgba,
    uniform_list,
};

use crate::model::{
    Album, BackendCommand, ContainerKind, DetailContent, LibraryItemKind, Playlist, Track,
    format_duration_shared, format_release_date,
};
use crate::ui::components::{
    ClickCallback, artwork_view, media_card, pill_button, pill_button_icon, track_row,
};
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_HOVER, ACCENT_SOFT, BG_ELEVATED, BG_SURFACE, BG_SURFACE_HOVER, BG_WINDOW,
    BORDER, STATUS_ERROR, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{
    AlbumSortField, AppleMusicApp, DetailKey, DirtyPanes, FocusedInput, NavRoute, SongSortField,
};

#[derive(PartialEq, Eq)]
enum FeedLayoutKey {
    Home {
        cols: usize,
        is_authorized: bool,
        preview_only: bool,
        home_rev: u64,
        charts_rev: u64,
    },
    NewReleases {
        cols: usize,
        is_authorized: bool,
        new_releases_rev: u64,
        charts_rev: u64,
    },
    Charts {
        cols: usize,
        charts_rev: u64,
    },
    Search {
        cols: usize,
        search_rev: u64,
    },
    ArtistDetail {
        cols: usize,
        req_key: String,
        detail_rev: u64,
    },
}

#[derive(Clone, Copy)]
enum TrackSource {
    HomeRecent,
    HomeRec(usize),
    HomeChartSongs,
    NewReleasesExtra(usize),
    ChartsSongs,
    SearchSongs,
    DetailArtistTopSongs,
}

#[derive(Clone, Copy)]
enum ShelfSource {
    HomeRecentMixed,
    HomeRecMixed(usize),
    HomeChartAlbums,
    GuestRecentAlbums,
    NewReleasesForYou,
    NewReleasesExtraMixed(usize),
    ChartsAlbums,
    ChartsPlaylists,
    SearchAlbums,
    SearchPlaylists,
    DetailArtistAlbums,
}

#[derive(Clone)]
enum FeedRow {
    HomeGuestBanner,
    HomePreviewBanner,
    NewReleasesGuestBanner,
    NewReleasesMixHero,
    SearchErrorBanner,
    ArtistHero,
    SectionHeader {
        title: SharedString,
        subtitle: Option<SharedString>,
        top_gap: bool,
    },
    EmptyNote(SharedString),
    TrackItem {
        source: TrackSource,
        prefix: &'static str,
        index: usize,
    },
    CardShelfRow {
        source: ShelfSource,
        start: usize,
        end: usize,
    },
    ArtistChipsRow {
        start: usize,
        end: usize,
    },
}

struct FeedCacheSlot {
    key: Option<FeedLayoutKey>,
    list_state: ListState,
    rows: Rc<Vec<FeedRow>>,
}

impl Default for FeedCacheSlot {
    fn default() -> Self {
        Self {
            key: None,
            list_state: ListState::new(0, ListAlignment::Top, px(320.)),
            rows: Rc::new(Vec::new()),
        }
    }
}

impl FeedCacheSlot {
    fn ensure(&mut self, key: FeedLayoutKey, build: impl FnOnce() -> Vec<FeedRow>) {
        if self.key.as_ref() != Some(&key) {
            let built = build();
            let count = built.len();
            self.key = Some(key);
            self.rows = Rc::new(built);
            self.list_state.reset(count);
        }
    }
}

#[derive(Default)]
pub struct FeedListCache {
    home: FeedCacheSlot,
    new_releases: FeedCacheSlot,
    charts: FeedCacheSlot,
    search: FeedCacheSlot,
    artist: FeedCacheSlot,
}

pub fn render_main_area(
    app: &mut AppleMusicApp,
    feed_cache: &mut FeedListCache,
    main_width: Pixels,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let show_album_col = main_width >= px(640.);
    let cols = (((f32::from(main_width) - 48.0).max(180.0)) / 184.0)
        .floor()
        .max(1.0) as usize;
    let route = app.active_route.clone();
    app.ensure_library_filtered_for(&route);

    let header = render_top_bar(app, cx);
    let content = match route {
        NavRoute::Home => render_home_view(app, &mut feed_cache.home, cols, show_album_col, cx),
        NavRoute::NewReleases => render_new_releases_view(
            app,
            &mut feed_cache.new_releases,
            cols,
            show_album_col,
            cx,
        ),
        NavRoute::Charts => {
            render_charts_view(app, &mut feed_cache.charts, cols, show_album_col, cx)
        }
        NavRoute::Search => {
            render_search_view(app, &mut feed_cache.search, cols, show_album_col, cx)
        }
        NavRoute::LibrarySongs => render_library_songs_view(app, show_album_col, cx),
        NavRoute::LibraryAlbums => render_library_albums_view(app, cols, cx),
        NavRoute::LibraryArtists => render_library_artists_view(app, cx),
        NavRoute::Detail(key) => {
            render_detail_view(app, &mut feed_cache.artist, &key, cols, show_album_col, cx)
        }
    };

    div()
        .size_full()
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
    let title: SharedString = match &app.active_route {
        NavRoute::Home => SharedString::new_static("Home"),
        NavRoute::NewReleases => SharedString::new_static("New Releases"),
        NavRoute::Charts => SharedString::new_static("Top Charts"),
        NavRoute::Search => SharedString::new_static("Catalog Search"),
        NavRoute::LibrarySongs => {
            SharedString::from(format!("Songs ({})", app.filtered_song_indices.len()))
        }
        NavRoute::LibraryAlbums => {
            SharedString::from(format!("Albums ({})", app.filtered_album_indices.len()))
        }
        NavRoute::LibraryArtists => {
            SharedString::from(format!("Artists ({})", app.filtered_artist_indices.len()))
        }
        NavRoute::Detail(key) => SharedString::from(key.title().to_string()),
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
                    c(BORDER)
                })
                .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(c(TEXT_PRIMARY))
                .max_w(px(360.))
                .truncate()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.notification = None;
                    this.notify_panes(DirtyPanes::MAIN, cx);
                }))
                .child(msg.clone()),
        );
    }

    if show_filter {
        let filter_focused = app.focused_input == FocusedInput::LibraryFilter;
        let empty = app.library_filter.is_empty();
        let filter_selected = filter_focused && app.select_all_active && !empty;
        let text: SharedString = if empty {
            if filter_focused {
                SharedString::new_static("Type to filter…")
            } else {
                SharedString::new_static("Filter library…")
            }
        } else if filter_focused && !filter_selected {
            SharedString::from(format!("{}|", app.library_filter))
        } else {
            SharedString::from(app.library_filter.clone())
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
                    let was_search = this.focused_input == FocusedInput::CatalogSearch;
                    this.focused_input = FocusedInput::LibraryFilter;
                    this.select_all_active = false;
                    window.focus(&this.focus_handle, cx);
                    let mask = if was_search {
                        DirtyPanes::MAIN | DirtyPanes::SIDEBAR
                    } else {
                        DirtyPanes::MAIN
                    };
                    this.notify_panes(mask, cx);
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
                                this.mark_library_filter_changed();
                                this.notify_panes(DirtyPanes::MAIN, cx);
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

fn push_card_rows(rows: &mut Vec<FeedRow>, source: ShelfSource, total: usize, cols: usize) {
    let step = cols.max(1);
    let mut start = 0;
    while start < total {
        let end = (start + step).min(total);
        rows.push(FeedRow::CardShelfRow { source, start, end });
        start = end;
    }
}

fn render_feed_list(
    slot: &mut FeedCacheSlot,
    show_album_col: bool,
    cx: &Context<AppleMusicApp>,
) -> AnyElement {
    let rows = Rc::clone(&slot.rows);
    let app_weak = cx.weak_entity();
    div()
        .flex_1()
        .min_h_0()
        .child(
            list(slot.list_state.clone(), move |row_idx, _window, cx| {
                let Some(row) = rows.get(row_idx) else {
                    return div().into_any_element();
                };
                app_weak
                    .update(cx, |app, app_cx| {
                        div()
                            .id(("feed-row", row_idx))
                            .w_full()
                            .child(render_feed_row(app, row, show_album_col, app_cx))
                            .into_any_element()
                    })
                    .unwrap_or_else(|_| div().into_any_element())
            })
            .size_full()
            .p_5(),
        )
        .into_any_element()
}

fn render_home_view(
    app: &mut AppleMusicApp,
    slot: &mut FeedCacheSlot,
    cols: usize,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let key = FeedLayoutKey::Home {
        cols,
        is_authorized: app.is_authorized,
        preview_only: app.preview_only,
        home_rev: app.home_rev,
        charts_rev: app.charts_rev,
    };

    slot.ensure(key, || {
        let mut rows = Vec::new();
        if !app.is_authorized {
            rows.push(FeedRow::HomeGuestBanner);
        } else if app.preview_only {
            rows.push(FeedRow::HomePreviewBanner);
        }

        let recent_shelf_len =
            app.home.recently_played_albums.len() + app.home.recently_played_playlists.len();
        if recent_shelf_len > 0 {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Recently Played"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            push_card_rows(&mut rows, ShelfSource::HomeRecentMixed, recent_shelf_len, cols);
        }

        if !app.home.recently_played_tracks.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Recent Tracks"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            for idx in 0..app.home.recently_played_tracks.len() {
                rows.push(FeedRow::TrackItem {
                    source: TrackSource::HomeRecent,
                    prefix: "home-recent-trk",
                    index: idx,
                });
            }
        }

        for (g_idx, group) in app.home.recommendations.iter().enumerate() {
            let mix_len = group.albums.len() + group.playlists.len();
            if mix_len == 0 && group.tracks.is_empty() {
                continue;
            }
            rows.push(FeedRow::SectionHeader {
                title: group.title.clone(),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            if mix_len > 0 {
                push_card_rows(&mut rows, ShelfSource::HomeRecMixed(g_idx), mix_len, cols);
            }
            for idx in 0..group.tracks.len() {
                rows.push(FeedRow::TrackItem {
                    source: TrackSource::HomeRec(g_idx),
                    prefix: "home-rec-trk",
                    index: idx,
                });
            }
        }

        if !app.charts.albums.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Top Albums"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            push_card_rows(
                &mut rows,
                ShelfSource::HomeChartAlbums,
                app.charts.albums.len().min(12),
                cols,
            );
        }

        if !app.charts.songs.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Top Songs"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            for idx in 0..app.charts.songs.len().min(10) {
                rows.push(FeedRow::TrackItem {
                    source: TrackSource::HomeChartSongs,
                    prefix: "home-chart-trk",
                    index: idx,
                });
            }
        }
        rows
    });

    render_feed_list(slot, show_album_col, cx)
}

fn render_new_releases_view(
    app: &mut AppleMusicApp,
    slot: &mut FeedCacheSlot,
    cols: usize,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if app.is_authorized && app.new_releases.is_empty() {
        return empty_state("Loading New Releases from artists you listen to…");
    }

    let key = FeedLayoutKey::NewReleases {
        cols,
        is_authorized: app.is_authorized,
        new_releases_rev: app.new_releases_rev,
        charts_rev: app.charts_rev,
    };

    slot.ensure(key, || {
        let mut rows = Vec::new();
        if !app.is_authorized {
            rows.push(FeedRow::NewReleasesGuestBanner);
            if !app.guest_recent_album_indices.is_empty() {
                rows.push(FeedRow::SectionHeader {
                    title: SharedString::new_static("Recent Chart Albums"),
                    subtitle: None,
                    top_gap: true,
                });
                push_card_rows(
                    &mut rows,
                    ShelfSource::GuestRecentAlbums,
                    app.guest_recent_album_indices.len(),
                    cols,
                );
            }
            return rows;
        }

        if app.new_releases.new_music_mix.is_some() {
            rows.push(FeedRow::NewReleasesMixHero);
        }

        if !app.new_releases.for_you.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("New Releases for You"),
                subtitle: Some(SharedString::new_static(
                    "Latest albums & singles from artists you listen to",
                )),
                top_gap: !rows.is_empty(),
            });
            push_card_rows(
                &mut rows,
                ShelfSource::NewReleasesForYou,
                app.new_releases.for_you.len(),
                cols,
            );
        }

        for (g_idx, group) in app.new_releases.extra_shelves.iter().enumerate() {
            let mix_len = group.albums.len() + group.playlists.len();
            if mix_len == 0 && group.tracks.is_empty() {
                continue;
            }
            rows.push(FeedRow::SectionHeader {
                title: group.title.clone(),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            if mix_len > 0 {
                push_card_rows(
                    &mut rows,
                    ShelfSource::NewReleasesExtraMixed(g_idx),
                    mix_len,
                    cols,
                );
            }
            for idx in 0..group.tracks.len() {
                rows.push(FeedRow::TrackItem {
                    source: TrackSource::NewReleasesExtra(g_idx),
                    prefix: "nr-extra-trk",
                    index: idx,
                });
            }
        }
        rows
    });

    render_feed_list(slot, show_album_col, cx)
}

fn render_charts_view(
    app: &mut AppleMusicApp,
    slot: &mut FeedCacheSlot,
    cols: usize,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if app.charts.songs.is_empty() && app.charts.albums.is_empty() {
        return empty_state("Loading Top Charts from Apple Music…");
    }

    let key = FeedLayoutKey::Charts {
        cols,
        charts_rev: app.charts_rev,
    };

    slot.ensure(key, || {
        let mut rows = Vec::new();
        if !app.charts.songs.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Top Songs"),
                subtitle: None,
                top_gap: false,
            });
            for idx in 0..app.charts.songs.len() {
                rows.push(FeedRow::TrackItem {
                    source: TrackSource::ChartsSongs,
                    prefix: "charts-song",
                    index: idx,
                });
            }
        }
        if !app.charts.albums.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Top Albums"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            push_card_rows(
                &mut rows,
                ShelfSource::ChartsAlbums,
                app.charts.albums.len(),
                cols,
            );
        }
        if !app.charts.playlists.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Top Playlists"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            push_card_rows(
                &mut rows,
                ShelfSource::ChartsPlaylists,
                app.charts.playlists.len(),
                cols,
            );
        }
        rows
    });

    render_feed_list(slot, show_album_col, cx)
}

fn render_search_view(
    app: &mut AppleMusicApp,
    slot: &mut FeedCacheSlot,
    cols: usize,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    if app.search_loading {
        return empty_state("Searching Apple Music catalog…");
    }

    let Some(res) = &app.search_results else {
        let mut landing = div().flex_1().p_6().flex().flex_col().gap_5();

        if let Some(err) = &app.search_error {
            landing = landing.child(search_error_banner(err));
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
        if let Some(err) = &app.search_error {
            return div()
                .flex_1()
                .p_6()
                .flex()
                .flex_col()
                .gap_4()
                .child(search_error_banner(err))
                .child(empty_state(&format!(
                    "No catalog results found for \"{}\".",
                    res.query
                )))
                .into_any_element();
        }
        return empty_state(&format!("No catalog results found for \"{}\".", res.query));
    }

    let key = FeedLayoutKey::Search {
        cols,
        search_rev: app.search_rev,
    };

    slot.ensure(key, || {
        let mut rows = Vec::new();
        if app.search_error.is_some() {
            rows.push(FeedRow::SearchErrorBanner);
        }
        if !res.songs.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Songs"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            for idx in 0..res.songs.len() {
                rows.push(FeedRow::TrackItem {
                    source: TrackSource::SearchSongs,
                    prefix: "search-song",
                    index: idx,
                });
            }
        }
        if !res.albums.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Albums"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            push_card_rows(&mut rows, ShelfSource::SearchAlbums, res.albums.len(), cols);
        }
        if !res.artists.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Artists"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            let chip_step = cols.max(1);
            let mut start = 0;
            while start < res.artists.len() {
                let end = (start + chip_step).min(res.artists.len());
                rows.push(FeedRow::ArtistChipsRow { start, end });
                start = end;
            }
        }
        if !res.playlists.is_empty() {
            rows.push(FeedRow::SectionHeader {
                title: SharedString::new_static("Playlists"),
                subtitle: None,
                top_gap: !rows.is_empty(),
            });
            push_card_rows(
                &mut rows,
                ShelfSource::SearchPlaylists,
                res.playlists.len(),
                cols,
            );
        }
        rows
    });

    render_feed_list(slot, show_album_col, cx)
}

fn render_feed_row(
    app: &mut AppleMusicApp,
    row: &FeedRow,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    match row {
        FeedRow::HomeGuestBanner => div()
            .p_5()
            .mb_4()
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
            )
            .into_any_element(),

        FeedRow::HomePreviewBanner => div()
            .px_4()
            .py_3()
            .mb_4()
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
            )
            .into_any_element(),

        FeedRow::NewReleasesGuestBanner => div()
            .p_5()
            .mb_4()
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
            )
            .into_any_element(),

        FeedRow::NewReleasesMixHero => {
            let Some(mix) = &app.new_releases.new_music_mix else {
                return div().into_any_element();
            };
            let card_size = app.card_art_size();
            let art_path = app.artwork_for(mix.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
            let subtitle = mix
                .description
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    SharedString::new_static(
                        "Fresh tracks from artists you listen to, updated weekly.",
                    )
                });
            let pl_id_play = mix.id.to_string();
            let pl_id_open = mix.id.to_string();
            let pl_name = mix.name.to_string();
            let mix_title = mix.name.clone();
            let is_lib = mix.is_library;

            div()
                .pb_4()
                .child(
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
                                    pill_button_icon("nr-mix-play", Icon::Play, "Play", true)
                                        .on_click(cx.listener(move |this, _ev, _window, _cx| {
                                            this.play_container(
                                                ContainerKind::Playlist,
                                                pl_id_play.clone(),
                                                None,
                                            );
                                        })),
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
                )
                .into_any_element()
        }

        FeedRow::SearchErrorBanner => {
            let err = app.search_error.as_deref().unwrap_or("");
            div().pb_4().child(search_error_banner(err)).into_any_element()
        }

        FeedRow::ArtistHero => {
            let NavRoute::Detail(key) = &app.active_route else {
                return div().into_any_element();
            };
            let req_key = key.request_id();
            let Some(detail_arc) = app.details_cache.get(&req_key).cloned() else {
                return div().into_any_element();
            };
            let DetailContent::Artist {
                artist,
                top_songs,
                ..
            } = &*detail_arc
            else {
                return div().into_any_element();
            };
            let card_size = app.card_art_size();
            let art_path =
                app.artwork_for(artist.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
            let top_play = Arc::clone(top_songs);
            let top_shuf = Arc::clone(top_songs);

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
                            pill_button_icon(
                                "detail-art-play",
                                Icon::Play,
                                "Play Top Songs",
                                true,
                            )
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

            div()
                .flex()
                .items_center()
                .gap_5()
                .pb_4()
                .border_b_1()
                .border_color(c(BORDER))
                .child(artwork_view(art_path, 128.0, 64.0))
                .child(info_col)
                .into_any_element()
        }

        FeedRow::SectionHeader {
            title,
            subtitle,
            top_gap,
        } => {
            let mut hdr = div().flex().flex_col().gap_0p5().pb_3();
            if *top_gap {
                hdr = hdr.pt_6();
            }
            hdr = hdr.child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c(TEXT_PRIMARY))
                    .child(title.clone()),
            );
            if let Some(sub) = subtitle {
                hdr = hdr.child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(TEXT_SECONDARY))
                        .child(sub.clone()),
                );
            }
            hdr.into_any_element()
        }

        FeedRow::EmptyNote(msg) => div()
            .py_8()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(14.))
            .text_color(c(TEXT_MUTED))
            .child(msg.clone())
            .into_any_element(),

        FeedRow::TrackItem {
            source,
            prefix,
            index,
        } => {
            let Some(tracks) = resolve_track_source(app, *source) else {
                return div().into_any_element();
            };
            render_single_track_row(app, prefix, tracks, *index, show_album_col, cx)
        }

        FeedRow::CardShelfRow { source, start, end } => {
            let mut row = div().w_full().pb_3().flex().items_start().gap_3();
            match *source {
                ShelfSource::HomeRecentMixed => {
                    let albums_len = app.home.recently_played_albums.len();
                    let home = Arc::clone(&app.home);
                    for i in *start..*end {
                        if i < albums_len {
                            row = row.child(render_album_card(
                                app,
                                "home-rec-alb",
                                i,
                                &home.recently_played_albums[i],
                                cx,
                            ));
                        } else {
                            let pi = i - albums_len;
                            if let Some(pl) = home.recently_played_playlists.get(pi) {
                                row = row.child(render_playlist_card(
                                    app,
                                    "home-rec-pl",
                                    pi,
                                    pl,
                                    cx,
                                ));
                            }
                        }
                    }
                }
                ShelfSource::HomeRecMixed(g_idx) => {
                    let home = Arc::clone(&app.home);
                    if let Some(group) = home.recommendations.get(g_idx) {
                        let albums_len = group.albums.len();
                        for i in *start..*end {
                            if i < albums_len {
                                row = row.child(render_album_card(
                                    app,
                                    "home-grp-alb",
                                    i,
                                    &group.albums[i],
                                    cx,
                                ));
                            } else {
                                let pi = i - albums_len;
                                if let Some(pl) = group.playlists.get(pi) {
                                    row = row.child(render_playlist_card(
                                        app,
                                        "home-grp-pl",
                                        pi,
                                        pl,
                                        cx,
                                    ));
                                }
                            }
                        }
                    }
                }
                ShelfSource::HomeChartAlbums => {
                    let charts = Arc::clone(&app.charts);
                    for i in *start..*end {
                        if let Some(album) = charts.albums.get(i) {
                            row = row.child(render_album_card(
                                app,
                                "home-chart-alb",
                                i,
                                album,
                                cx,
                            ));
                        }
                    }
                }
                ShelfSource::GuestRecentAlbums => {
                    let charts = Arc::clone(&app.charts);
                    for i in *start..*end {
                        if let Some(&alb_idx) = app.guest_recent_album_indices.get(i)
                            && let Some(album) = charts.albums.get(alb_idx)
                        {
                            row = row.child(render_release_card(
                                app,
                                "nr-guest-alb",
                                i,
                                album,
                                cx,
                            ));
                        }
                    }
                }
                ShelfSource::NewReleasesForYou => {
                    let nr = Arc::clone(&app.new_releases);
                    for i in *start..*end {
                        if let Some(album) = nr.for_you.get(i) {
                            row = row.child(render_release_card(app, "nr-for-you", i, album, cx));
                        }
                    }
                }
                ShelfSource::NewReleasesExtraMixed(g_idx) => {
                    let nr = Arc::clone(&app.new_releases);
                    if let Some(group) = nr.extra_shelves.get(g_idx) {
                        let albums_len = group.albums.len();
                        for i in *start..*end {
                            if i < albums_len {
                                row = row.child(render_release_card(
                                    app,
                                    "nr-extra-alb",
                                    i,
                                    &group.albums[i],
                                    cx,
                                ));
                            } else {
                                let pi = i - albums_len;
                                if let Some(pl) = group.playlists.get(pi) {
                                    row = row.child(render_playlist_card(
                                        app,
                                        "nr-extra-pl",
                                        pi,
                                        pl,
                                        cx,
                                    ));
                                }
                            }
                        }
                    }
                }
                ShelfSource::ChartsAlbums => {
                    let charts = Arc::clone(&app.charts);
                    for i in *start..*end {
                        if let Some(album) = charts.albums.get(i) {
                            row = row.child(render_album_card(app, "charts-alb", i, album, cx));
                        }
                    }
                }
                ShelfSource::ChartsPlaylists => {
                    let charts = Arc::clone(&app.charts);
                    for i in *start..*end {
                        if let Some(pl) = charts.playlists.get(i) {
                            row = row.child(render_playlist_card(app, "charts-pl", i, pl, cx));
                        }
                    }
                }
                ShelfSource::SearchAlbums => {
                    if let Some(res) = app.search_results.clone() {
                        for i in *start..*end {
                            if let Some(album) = res.albums.get(i) {
                                row = row.child(render_album_card(app, "search-alb", i, album, cx));
                            }
                        }
                    }
                }
                ShelfSource::SearchPlaylists => {
                    if let Some(res) = app.search_results.clone() {
                        for i in *start..*end {
                            if let Some(pl) = res.playlists.get(i) {
                                row = row.child(render_playlist_card(app, "search-pl", i, pl, cx));
                            }
                        }
                    }
                }
                ShelfSource::DetailArtistAlbums => {
                    let req_key = match &app.active_route {
                        NavRoute::Detail(k) => Some(k.request_id()),
                        _ => None,
                    };
                    if let Some(req) = req_key
                        && let Some(detail) = app.details_cache.get(&req).cloned()
                        && let DetailContent::Artist { albums, .. } = &*detail
                    {
                        for i in *start..*end {
                            if let Some(album) = albums.get(i) {
                                row = row.child(render_album_card(app, "dart-alb", i, album, cx));
                            }
                        }
                    }
                }
            }
            row.into_any_element()
        }

        FeedRow::ArtistChipsRow { start, end } => {
            let mut shelf = div().w_full().pb_2().flex().flex_wrap().gap_2();
            if let Some(res) = app.search_results.clone() {
                let thumb_size = app.thumb_art_size();
                for i in *start..*end {
                    let Some(artist) = res.artists.get(i) else {
                        continue;
                    };
                    let aid = artist.id.to_string();
                    let aname = artist.name.to_string();
                    let is_lib = artist.is_library;
                    let art_path = app.artwork_for(
                        artist.artwork_url.as_deref(),
                        thumb_size,
                        DirtyPanes::MAIN,
                    );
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
            }
            shelf.into_any_element()
        }
    }
}

fn resolve_track_source(app: &AppleMusicApp, source: TrackSource) -> Option<Arc<[Track]>> {
    match source {
        TrackSource::HomeRecent => Some(Arc::clone(&app.home.recently_played_tracks)),
        TrackSource::HomeRec(g_idx) => app
            .home
            .recommendations
            .get(g_idx)
            .map(|g| Arc::clone(&g.tracks)),
        TrackSource::HomeChartSongs => Some(Arc::clone(&app.charts.songs)),
        TrackSource::NewReleasesExtra(g_idx) => app
            .new_releases
            .extra_shelves
            .get(g_idx)
            .map(|g| Arc::clone(&g.tracks)),
        TrackSource::ChartsSongs => Some(Arc::clone(&app.charts.songs)),
        TrackSource::SearchSongs => app.search_results.as_ref().map(|r| Arc::clone(&r.songs)),
        TrackSource::DetailArtistTopSongs => {
            let NavRoute::Detail(key) = &app.active_route else {
                return None;
            };
            let req = key.request_id();
            let detail = app.details_cache.get(&req)?;
            match &**detail {
                DetailContent::Artist { top_songs, .. } => Some(Arc::clone(top_songs)),
                _ => None,
            }
        }
    }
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
            SharedString::from(format!("{label} {}", if sort_asc { "↑" } else { "↓" }))
        } else {
            SharedString::new_static(label)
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
                        let thumb_size = this.thumb_art_size();
                        let now_playing = this.playback.now_playing.as_ref();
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
                                this.artwork_for(
                                    track.artwork_url.as_deref(),
                                    thumb_size,
                                    DirtyPanes::MAIN,
                                )
                            } else {
                                None
                            };
                            let is_current = now_playing.is_some_and(|np| np.matches_track(track));
                            let next_id = track.effective_play_id().to_string();
                            let later_id = next_id.clone();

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
                                track,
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
    cols: usize,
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
            SharedString::from(format!("{label} {}", if sort_asc { "↑" } else { "↓" }))
        } else {
            SharedString::new_static(label)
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
                        let library_albums = Arc::clone(&this.library_albums);
                        let mut rows = Vec::with_capacity(range.len());
                        for row_idx in range {
                            let start = row_idx * cols;
                            let end = (start + cols).min(this.filtered_album_indices.len());
                            let mut row = div().w_full().h(px(236.)).flex().items_start().gap_3();
                            for vis_i in start..end {
                                if let Some(&alb_idx) = this.filtered_album_indices.get(vis_i)
                                    && let Some(album) = library_albums.get(alb_idx)
                                {
                                    row = row.child(render_album_card(
                                        this, "lib-alb", vis_i, album, cx,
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
                        let thumb_size = this.thumb_art_size();
                        let mut rows = Vec::with_capacity(range.len());
                        for vis_i in range {
                            let Some(&art_idx) = this.filtered_artist_indices.get(vis_i) else {
                                continue;
                            };
                            let Some(artist) = this.library_artists.get(art_idx) else {
                                continue;
                            };
                            let name = artist.name.clone();
                            let art_path = this.artwork_for(
                                artist.artwork_url.as_deref(),
                                thumb_size,
                                DirtyPanes::MAIN,
                            );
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
                                        if let Some(a) = this.library_artists.get(art_idx) {
                                            let target_id = a
                                                .catalog_id
                                                .as_ref()
                                                .unwrap_or(&a.id)
                                                .to_string();
                                            let is_lib = target_id.starts_with("r.");
                                            let title = a.name.to_string();
                                            this.open_artist(target_id, is_lib, title, cx);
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
    artist_slot: &mut FeedCacheSlot,
    key: &DetailKey,
    cols: usize,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let req_key = key.request_id();
    let Some(detail) = app.details_cache.get(&req_key).cloned() else {
        return empty_state("Loading details…");
    };
    let card_size = app.card_art_size();

    match &*detail {
        DetailContent::Album { album, tracks } => {
            let art_path =
                app.artwork_for(album.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
            let mut extra_meta: Vec<SharedString> = Vec::new();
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
                format_duration_shared(total_secs)
            );

            let album_id_play = album.id.to_string();
            let album_id_shuf = album.id.to_string();
            let add_lib_id = album
                .catalog_id
                .as_ref()
                .unwrap_or(&album.id)
                .to_string();
            let in_library = album.is_library
                || app.library_catalog_album_ids.contains(album.id.as_str())
                || album
                    .catalog_id
                    .as_ref()
                    .is_some_and(|cid| app.library_catalog_album_ids.contains(cid.as_str()));

            let artist_name_btn = album.artist.clone();
            let artist_id_nav = album.artist_id.as_ref().map(|s| s.to_string());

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
                                this.open_artist(aid, is_lib, artist_name_btn.to_string(), cx);
                            } else if let Some(found) = this
                                .library_artists
                                .iter()
                                .find(|a| a.name.eq_ignore_ascii_case(&artist_name_btn))
                            {
                                let target_id = found
                                    .catalog_id
                                    .as_ref()
                                    .unwrap_or(&found.id)
                                    .to_string();
                                let is_lib = target_id.starts_with("r.");
                                let name = found.name.to_string();
                                this.open_artist(target_id, is_lib, name, cx);
                            } else {
                                this.search_query = artist_name_btn.to_string();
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
                                let tracks_arc = Arc::clone(tracks);
                                render_detail_track_range(this, "dalb", &tracks_arc, range, false, cx)
                            }),
                        )
                        .size_full()
                        .track_scroll(&app.detail_scroll_handle),
                    ),
                )
                .into_any_element()
        }
        DetailContent::Playlist { playlist, tracks } => {
            let art_path =
                app.artwork_for(playlist.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
            let pl_id_play = playlist.id.to_string();
            let pl_id_shuf = playlist.id.to_string();
            let pl_id_lib = playlist.id.to_string();
            let show_add = app.is_authorized && !playlist.is_library;

            let total_secs: f64 = tracks.iter().map(|t| t.duration_secs()).sum();
            let track_word = if tracks.len() == 1 { "song" } else { "songs" };
            let summary_text = format!(
                "{} {track_word} · {}",
                tracks.len(),
                format_duration_shared(total_secs)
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
                                let tracks_arc = Arc::clone(tracks);
                                render_detail_track_range(
                                    this,
                                    "dpl",
                                    &tracks_arc,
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
            top_songs, albums, ..
        } => {
            let layout_key = FeedLayoutKey::ArtistDetail {
                cols,
                req_key,
                detail_rev: app.detail_rev,
            };
            artist_slot.ensure(layout_key, || {
                let mut rows = vec![FeedRow::ArtistHero];
                if !top_songs.is_empty() {
                    rows.push(FeedRow::SectionHeader {
                        title: SharedString::new_static("Top Songs"),
                        subtitle: None,
                        top_gap: true,
                    });
                    for idx in 0..top_songs.len() {
                        rows.push(FeedRow::TrackItem {
                            source: TrackSource::DetailArtistTopSongs,
                            prefix: "dart-song",
                            index: idx,
                        });
                    }
                }
                if !albums.is_empty() {
                    rows.push(FeedRow::SectionHeader {
                        title: SharedString::new_static("Albums"),
                        subtitle: None,
                        top_gap: true,
                    });
                    push_card_rows(&mut rows, ShelfSource::DetailArtistAlbums, albums.len(), cols);
                }
                if top_songs.is_empty() && albums.is_empty() {
                    rows.push(FeedRow::EmptyNote(SharedString::new_static(
                        "No songs or albums available for this artist.",
                    )));
                }
                rows
            });

            render_feed_list(artist_slot, show_album_col, cx)
        }
    }
}

fn render_single_track_row(
    app: &mut AppleMusicApp,
    prefix: &'static str,
    tracks: Arc<[Track]>,
    idx: usize,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let Some(track) = tracks.get(idx) else {
        return div().into_any_element();
    };
    let thumb_size = app.thumb_art_size();
    let art_path = if show_album_col {
        app.artwork_for(track.artwork_url.as_deref(), thumb_size, DirtyPanes::MAIN)
    } else {
        None
    };
    let is_current = app
        .playback
        .now_playing
        .as_ref()
        .is_some_and(|np| np.matches_track(track));
    let is_playing = app.playback.state.is_playing();
    let next_id = track.effective_play_id().to_string();
    let later_id = next_id.clone();

    let in_library = track.is_library
        || track
            .effective_catalog_id()
            .is_some_and(|cid| app.library_catalog_song_ids.contains(cid));
    let add_id = track
        .effective_catalog_id()
        .filter(|_| app.is_authorized && !in_library)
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

    track_row(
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
            let _ = this.cmd_tx.send(BackendCommand::PlayNext(next_id.clone()));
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
    )
}

fn render_detail_track_range(
    app: &mut AppleMusicApp,
    prefix: &'static str,
    tracks: &Arc<[Track]>,
    range: std::ops::Range<usize>,
    show_album_col: bool,
    cx: &mut Context<AppleMusicApp>,
) -> Vec<AnyElement> {
    let mut rows = Vec::with_capacity(range.len());
    for idx in range {
        rows.push(render_single_track_row(
            app,
            prefix,
            Arc::clone(tracks),
            idx,
            show_album_col,
            cx,
        ));
    }
    rows
}

fn render_album_card(
    app: &mut AppleMusicApp,
    prefix: &'static str,
    idx: usize,
    album: &Album,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let card_size = app.card_art_size();
    let art_path = app.artwork_for(album.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
    let subtitle: SharedString = match &album.release_year {
        Some(year) if !album.artist.is_empty() => {
            SharedString::from(format!("{} · {}", album.artist, year))
        }
        _ => album.artist.clone(),
    };
    let aid = album.id.to_string();
    let aid_play = aid.clone();
    let aname = album.name.to_string();
    let is_lib = album.is_library;
    let on_play: ClickCallback = Box::new(cx.listener(move |this, _ev, _window, _cx| {
        this.play_container(ContainerKind::Album, aid_play.clone(), None);
    }));

    media_card(
        (SharedString::new_static(prefix), idx),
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
    prefix: &'static str,
    idx: usize,
    album: &Album,
    cx: &mut Context<AppleMusicApp>,
) -> AnyElement {
    let card_size = app.card_art_size();
    let art_path = app.artwork_for(album.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
    let date_label = album
        .release_date
        .as_deref()
        .map(format_release_date)
        .filter(|s| !s.is_empty())
        .or_else(|| album.release_year.clone())
        .unwrap_or_else(|| SharedString::new_static(""));
    let meta: SharedString = match (date_label.is_empty(), album.is_single) {
        (false, true) => SharedString::from(format!("{date_label} · Single")),
        (false, false) => date_label,
        (true, true) => SharedString::new_static("Single"),
        (true, false) => SharedString::new_static(""),
    };

    let aid = album.id.to_string();
    let aid_play = aid.clone();
    let aname = album.name.to_string();
    let is_lib = album.is_library;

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
                .id("rel-play")
                .absolute()
                .bottom_2()
                .right_2()
                .w(px(34.))
                .h(px(34.))
                .rounded_full()
                .bg(c(ACCENT))
                .hover(|s| s.bg(c(ACCENT_HOVER)))
                .opacity(0.0)
                .group_hover("release-card", |s| s.opacity(1.0))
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
        .id((SharedString::new_static(prefix), idx))
        .group("release-card")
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
    let card_size = app.card_art_size();
    let art_path = app.artwork_for(pl.artwork_url.as_deref(), card_size, DirtyPanes::MAIN);
    let subtitle = pl
        .curator
        .clone()
        .unwrap_or_else(|| SharedString::new_static("Playlist"));
    let pid = pl.id.to_string();
    let pid_play = pid.clone();
    let pname = pl.name.to_string();
    let is_lib = pl.is_library;
    let on_play: ClickCallback = Box::new(cx.listener(move |this, _ev, _window, _cx| {
        this.play_container(ContainerKind::Playlist, pid_play.clone(), None);
    }));

    media_card(
        (SharedString::new_static(prefix), idx),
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
    label: SharedString,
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
