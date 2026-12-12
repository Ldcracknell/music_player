use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};

use crate::model::{BackendCommand, EngineStatus};
use crate::ui::components::pill_button;
use crate::ui::icons::{Icon, icon};
use crate::ui::theme::{
    ACCENT, ACCENT_SOFT, BG_ELEVATED, BG_SIDEBAR, BG_SURFACE, BG_SURFACE_HOVER, BORDER,
    STATUS_ERROR, STATUS_READY, STATUS_WARN, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, c,
};
use crate::ui::{AppleMusicApp, DetailKey, FocusedInput, NavRoute};

pub fn render_sidebar(app: &mut AppleMusicApp, cx: &mut Context<AppleMusicApp>) -> AnyElement {
    let search_focused = app.focused_input == FocusedInput::CatalogSearch;
    let query_empty = app.search_query.is_empty();
    let search_display = if query_empty {
        "Search Apple Music…".to_string()
    } else {
        app.search_query.clone()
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
            this.focused_input = FocusedInput::CatalogSearch;
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(icon(Icon::Search, 14.0, c(TEXT_MUTED)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .text_color(if query_empty {
                    c(TEXT_MUTED)
                } else {
                    c(TEXT_PRIMARY)
                })
                .child(search_display),
        )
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
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        cx.stop_propagation();
                        this.search_query.clear();
                        cx.notify();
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
                c(BG_SIDEBAR)
            })
            .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
            .text_size(px(13.))
            .text_color(fg)
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.navigate_to(route.clone(), cx);
            }))
            .child(icon(kind, 15.0, icon_color))
            .child(label)
    };

    let active_playlist_id = match &app.active_route {
        NavRoute::Detail(DetailKey::Playlist { id, .. }) => Some(id.clone()),
        _ => None,
    };

    let mut playlists_col = div().flex().flex_col().gap_0p5();
    if app.library_playlists.is_empty() {
        playlists_col = playlists_col.child(
            div()
                .px_2p5()
                .py_1()
                .text_size(px(12.))
                .text_color(c(TEXT_MUTED))
                .child(if app.is_authorized {
                    "No playlists loaded"
                } else {
                    "Sign in to sync playlists"
                }),
        );
    } else {
        for (idx, pl) in app.library_playlists.iter().enumerate() {
            let pl_id = pl.id.clone();
            let pl_name = pl.name.clone();
            let is_lib = pl.is_library;
            let active = active_playlist_id.as_deref() == Some(pl_id.as_str());
            playlists_col = playlists_col.child(
                div()
                    .id(("sidebar-pl", idx))
                    .h(px(30.))
                    .px_2p5()
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(if active {
                        c(ACCENT_SOFT)
                    } else {
                        c(BG_SIDEBAR)
                    })
                    .hover(|s| s.bg(c(BG_SURFACE_HOVER)))
                    .text_size(px(13.))
                    .text_color(if active {
                        c(ACCENT)
                    } else {
                        c(TEXT_SECONDARY)
                    })
                    .truncate()
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        this.open_playlist(pl_id.clone(), is_lib, pl_name.clone(), cx);
                    }))
                    .child(pl.name.clone()),
            );
        }
    }

    let (dot_color, status_text) = match &app.engine_status {
        EngineStatus::Starting => (STATUS_WARN, "Starting engine…".to_string()),
        EngineStatus::Ready => (
            STATUS_READY,
            if app.is_authorized {
                format!("Connected · {}", app.storefront_id.to_uppercase())
            } else {
                "Preview mode · Guest".to_string()
            },
        ),
        EngineStatus::SigningIn => (STATUS_WARN, "Signing in…".to_string()),
        EngineStatus::Error(_) => (STATUS_ERROR, "Engine error".to_string()),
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
                                let _ = this.cmd_tx.send(BackendCommand::FetchNewReleases);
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
        .w(px(236.))
        .flex_none()
        .h_full()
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
                .flex_1()
                .min_h_0()
                .id("sidebar-scroll")
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(section_label("DISCOVER"))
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
                        .child(section_label("LIBRARY"))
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
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(section_label("PLAYLISTS"))
                        .child(playlists_col),
                ),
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

trait DivExt: Sized {
    fn when(self, cond: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if cond { f(self) } else { self }
    }
}

impl<T> DivExt for T {}

fn section_label(label: &'static str) -> impl IntoElement {
    div()
        .px_2p5()
        .pb_0p5()
        .text_size(px(10.))
        .text_color(c(TEXT_MUTED))
        .child(label)
}
