use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, rgba, uniform_list,
};

use crate::model::{BackendCommand, EngineStatus};
use crate::ui::components::{artwork_view, pill_button, pill_button_icon};
use crate::ui::icons::{Icon, icon, icon_spinning};
use crate::ui::theme::{
    ACCENT, ACCENT_SOFT, BG_ELEVATED, BG_SIDEBAR, BG_SURFACE, BG_SURFACE_HOVER, BORDER,
    STATUS_ERROR, STATUS_READY, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{AppleMusicApp, DetailKey, DirtyPanes, FocusedInput, NavRoute};

pub fn render_sidebar(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let search_focused = app.focused_input == FocusedInput::CatalogSearch;
    let query_empty = app.search_query.is_empty();
    let search_selected = search_focused && app.select_all_active && !query_empty;
    let search_display: SharedString = if query_empty {
        if search_focused {
            SharedString::new_static("Type to search…")
        } else {
            SharedString::new_static("Search Apple Music…")
        }
    } else if search_focused && !search_selected {
        SharedString::from(format!("{}|", app.search_query))
    } else {
        SharedString::from(app.search_query.clone())
    };

    let search_box = div()
        .id("sidebar-search-box")
        .h(px(34.))
        .px_2p5()
        .rounded(px(8.))
        .bg(c(BG_SURFACE))
        .border_1()
        .border_color(if search_focused {
            c(ACCENT)
        } else {
            c(BORDER)
        })
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .on_click(cx.listener(|this, _ev, window, cx| {
            let was_filter = this.focused_input == FocusedInput::LibraryFilter;
            this.focused_input = FocusedInput::CatalogSearch;
            this.select_all_active = false;
            window.focus(&this.focus_handle, cx);
            let mask = if was_filter {
                DirtyPanes::SIDEBAR | DirtyPanes::MAIN
            } else {
                DirtyPanes::SIDEBAR
            };
            this.notify_panes(mask, cx);
        }))
        .child(icon(Icon::Search, 14.0, c(TEXT_MUTED)))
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
                        .px(if search_selected { px(3.) } else { px(0.) })
                        .bg(if search_selected {
                            c(ACCENT_SOFT)
                        } else {
                            rgba(0)
                        })
                        .text_size(px(13.))
                        .text_color(if query_empty {
                            c(TEXT_MUTED)
                        } else {
                            c(TEXT_PRIMARY)
                        })
                        .child(search_display),
                ),
        )
        .when(app.search_loading, |el| {
            el.child(icon_spinning(Icon::Loader, 13.0, c(ACCENT)))
        })
        .when(!query_empty, |el| {
            el.child(
                div()
                    .id("sidebar-search-clear")
                    .p(px(2.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(c(BG_ELEVATED)))
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        cx.stop_propagation();
                        this.search_query.clear();
                        this.select_all_active = false;
                        this.focused_input = FocusedInput::CatalogSearch;
                        window.focus(&this.focus_handle, cx);
                        let mask = if this.active_route == NavRoute::Search {
                            DirtyPanes::SIDEBAR | DirtyPanes::MAIN
                        } else {
                            DirtyPanes::SIDEBAR
                        };
                        this.notify_panes(mask, cx);
                    }))
                    .child(icon(Icon::X, 13.0, c(TEXT_MUTED))),
            )
        });

    let nav_item = |id: &'static str, kind: Icon, label: &'static str, route: NavRoute, active: bool| {
        let fg = if active { c(ACCENT) } else { c(TEXT_PRIMARY) };
        let icon_color = if active { c(ACCENT) } else { c(TEXT_SECONDARY) };
        div()
            .id(id)
            .h(px(32.))
            .px_2p5()
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap_2p5()
            .cursor_pointer()
            .bg(if active {
                c(ACCENT_SOFT)
            } else {
                rgba(0)
            })
            .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
            .text_size(px(13.))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.navigate_to(route.clone(), cx);
            }))
            .child(icon(kind, 15.0, icon_color))
            .child(label)
    };

    let playlists_len = app.library_playlists.len();
    let playlists_header = if playlists_len == 0 {
        SharedString::new_static("PLAYLISTS")
    } else {
        SharedString::from(format!("PLAYLISTS · {playlists_len}"))
    };

    let playlists_body: AnyElement = if playlists_len == 0 {
        div()
            .px_2p5()
            .py_1()
            .text_size(px(12.))
            .text_color(c(TEXT_MUTED))
            .child(if app.is_authorized {
                "No playlists loaded"
            } else {
                "Sign in to sync playlists"
            })
            .into_any_element()
    } else {
        div()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list(
                    "sidebar-playlists-list",
                    playlists_len,
                    cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                        let thumb_size = this.thumb_art_size();
                        let active_playlist_id = match &this.active_route {
                            NavRoute::Detail(DetailKey::Playlist { id, .. }) => Some(id.as_str()),
                            _ => None,
                        };
                        let mut rows = Vec::with_capacity(range.len());

                        for idx in range {
                            let Some(pl) = this.library_playlists.get(idx) else {
                                continue;
                            };
                            let active = active_playlist_id == Some(pl.id.as_str());
                            let art_path = this.artwork_for(
                                pl.artwork_url.as_deref(),
                                thumb_size,
                                DirtyPanes::SIDEBAR,
                            );
                            let name = pl.name.clone();

                            rows.push(
                                div()
                                    .id(("sidebar-pl", idx))
                                    .w_full()
                                    .h(px(30.))
                                    .px_2p5()
                                    .rounded(px(7.))
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .bg(if active {
                                        c(ACCENT_SOFT)
                                    } else {
                                        rgba(0)
                                    })
                                    .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                                    .text_size(px(13.))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if active {
                                        c(ACCENT)
                                    } else {
                                        c(TEXT_SECONDARY)
                                    })
                                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                                        if let Some(pl) = this.library_playlists.get(idx) {
                                            let id = pl.id.to_string();
                                            let is_lib = pl.is_library;
                                            let title = pl.name.to_string();
                                            this.open_playlist(id, is_lib, title, cx);
                                        }
                                    }))
                                    .child(artwork_view(art_path, 20.0, 4.0))
                                    .child(div().flex_1().min_w_0().truncate().child(name))
                                    .into_any_element(),
                            );
                        }
                        rows
                    }),
                )
                .size_full()
                .track_scroll(&app.playlists_scroll_handle),
            )
            .into_any_element()
    };

    let (dot_color, status_text): (u32, SharedString) = match &app.engine_status {
        EngineStatus::Starting => (STATUS_WARN, SharedString::new_static("Starting engine…")),
        EngineStatus::Ready => (STATUS_READY, app.connected_label.clone()),
        EngineStatus::SigningIn => (STATUS_WARN, SharedString::new_static("Signing in…")),
        EngineStatus::Error(err) => (
            STATUS_ERROR,
            SharedString::from(format!("Engine error: {err}")),
        ),
    };

    let footer = if app.engine_status == EngineStatus::SigningIn {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                pill_button("cancel-signin-btn", "Cancel Sign-In", false).on_click(cx.listener(
                    |this, _ev, _window, _cx| {
                        let _ = this.cmd_tx.send(BackendCommand::CancelSignIn);
                    },
                )),
            )
    } else if matches!(app.engine_status, EngineStatus::Error(_)) {
        div().flex().flex_col().gap_1p5().child(
            pill_button_icon(
                "reconnect-engine-btn",
                Icon::RefreshCw,
                "Reconnect Engine",
                true,
            )
            .on_click(cx.listener(|this, _ev, _window, _cx| {
                let _ = this.cmd_tx.send(BackendCommand::RestartEngine);
            })),
        )
    } else if app.is_authorized {
        div()
            .flex()
            .flex_col()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .gap_1p5()
                    .child(
                        pill_button("refresh-lib-btn", "Sync Library", false)
                            .flex_1()
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                let _ = this.cmd_tx.send(BackendCommand::RefreshLibrary);
                                let _ = this.cmd_tx.send(BackendCommand::FetchHome);
                                let _ = this
                                    .cmd_tx
                                    .send(BackendCommand::FetchNewReleases { force: false });
                                this.set_notification("Refreshing Apple Music Library…", false, cx);
                            })),
                    )
                    .child(
                        pill_button("sign-out-btn", "Sign Out", false).on_click(cx.listener(
                            |this, _ev, _window, _cx| {
                                let _ = this.cmd_tx.send(BackendCommand::SignOut);
                            },
                        )),
                    ),
            )
    } else {
        div().flex().flex_col().gap_1p5().child(
            pill_button("sign-in-btn", "Sign In with Apple", true).on_click(cx.listener(
                |this, _ev, _window, _cx| {
                    let _ = this.cmd_tx.send(BackendCommand::StartSignIn);
                },
            )),
        )
    };

    div()
        .size_full()
        .bg(c(BG_SIDEBAR))
        .border_r_1()
        .border_color(c(BORDER))
        .p_3()
        .flex()
        .flex_col()
        .gap_4()
        .child(search_box)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(section_label(SharedString::new_static("DISCOVER")))
                        .child(nav_item(
                            "nav-home",
                            Icon::Home,
                            "Home",
                            NavRoute::Home,
                            app.active_route == NavRoute::Home,
                        ))
                        .child(nav_item(
                            "nav-new-releases",
                            Icon::Sparkles,
                            "New Releases",
                            NavRoute::NewReleases,
                            app.active_route == NavRoute::NewReleases,
                        ))
                        .child(nav_item(
                            "nav-charts",
                            Icon::TrendingUp,
                            "Top Charts",
                            NavRoute::Charts,
                            app.active_route == NavRoute::Charts,
                        ))
                        .child(nav_item(
                            "nav-search",
                            Icon::Search,
                            "Catalog Search",
                            NavRoute::Search,
                            app.active_route == NavRoute::Search,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(section_label(SharedString::new_static("LIBRARY")))
                        .child(nav_item(
                            "nav-songs",
                            Icon::Music2,
                            "Songs",
                            NavRoute::LibrarySongs,
                            app.active_route == NavRoute::LibrarySongs,
                        ))
                        .child(nav_item(
                            "nav-albums",
                            Icon::Disc3,
                            "Albums",
                            NavRoute::LibraryAlbums,
                            app.active_route == NavRoute::LibraryAlbums,
                        ))
                        .child(nav_item(
                            "nav-artists",
                            Icon::Users,
                            "Artists",
                            NavRoute::LibraryArtists,
                            app.active_route == NavRoute::LibraryArtists,
                        )),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(section_label(playlists_header))
                .child(playlists_body),
        )
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(c(BORDER))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(8.))
                                .h(px(8.))
                                .rounded(px(4.))
                                .bg(c(dot_color)),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(c(TEXT_SECONDARY))
                                .truncate()
                                .child(status_text),
                        ),
                )
                .child(footer),
        )
        .into_any_element()
}

fn section_label(label: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px_2p5()
        .pb_0p5()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c(TEXT_MUTED))
        .child(label.into())
}
