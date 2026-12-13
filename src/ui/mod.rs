pub mod components;
pub mod icons;
pub mod image_cache;
pub mod player_bar;
pub mod right_panel;
pub mod sidebar;
pub mod theme;
pub mod views;

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Empty, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent,
    NavigationDirection, ParentElement, Pixels, Render, ScrollHandle, ScrollStrategy,
    SharedString, Styled, Task, UniformListScrollHandle, WeakEntity, Window, div, px,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::BackendHandle;
use crate::model::{
    Album, Artist, BackendCommand, BackendEvent, ChartsFeed, ContainerKind, DetailContent,
    EngineStatus, HomeFeed, NewReleasesFeed, PlaybackSnapshot, Playlist, SearchResults, Track,
    TrackLyrics, active_lyric_index, artwork_cache_key_u64, compare_albums_by_release_desc,
    compute_queue_selection, effective_artwork_bucket,
};
use crate::ui::image_cache::LruImageCache;
use crate::ui::theme::{BG_WINDOW, TEXT_PRIMARY, c};

const MAX_DETAILS_CACHE_ENTRIES: usize = 24;
const MAX_LYRICS_CACHE_ENTRIES: usize = 32;
const MAX_ARTWORK_PATH_ENTRIES: usize = 2048;

pub struct DirtyPanes;

impl DirtyPanes {
    pub const SIDEBAR: u8 = 1 << 0;
    pub const MAIN: u8 = 1 << 1;
    pub const RIGHT_PANEL: u8 = 1 << 2;
    pub const PLAYER_BAR: u8 = 1 << 3;
    pub const ROOT: u8 = 1 << 4;
    pub const ALL: u8 =
        Self::SIDEBAR | Self::MAIN | Self::RIGHT_PANEL | Self::PLAYER_BAR | Self::ROOT;
}

pub struct SidebarView {
    app: WeakEntity<AppleMusicApp>,
}

impl Render for SidebarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app_ent) = self.app.upgrade() else {
            return Empty.into_any_element();
        };
        app_ent.update(cx, |app, app_cx| {
            crate::ui::sidebar::render_sidebar(app, app_cx)
        })
    }
}

pub struct MainAreaView {
    app: WeakEntity<AppleMusicApp>,
    feed_cache: crate::ui::views::FeedListCache,
}

impl Render for MainAreaView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app_ent) = self.app.upgrade() else {
            return Empty.into_any_element();
        };
        let viewport_w = window.viewport_size().width;
        let feed_cache = &mut self.feed_cache;
        app_ent.update(cx, |app, app_cx| {
            let panel_w = if app.right_panel.is_some() {
                px(320.)
            } else {
                px(0.)
            };
            let main_width = (viewport_w - px(236.) - panel_w).max(px(260.));
            crate::ui::views::render_main_area(app, feed_cache, main_width, app_cx)
        })
    }
}

pub struct RightPanelView {
    app: WeakEntity<AppleMusicApp>,
    pub last_lyric_scroll: Option<(SharedString, Option<usize>)>,
}

impl Render for RightPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app_ent) = self.app.upgrade() else {
            return Empty.into_any_element();
        };
        let last_lyric_scroll = &mut self.last_lyric_scroll;
        app_ent.update(cx, |app, app_cx| {
            let Some(mode) = app.right_panel else {
                return Empty.into_any_element();
            };
            crate::ui::right_panel::render_right_panel(
                app,
                mode,
                last_lyric_scroll,
                window,
                app_cx,
            )
        })
    }
}

pub struct PlayerBarView {
    app: WeakEntity<AppleMusicApp>,
}

impl Render for PlayerBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app_ent) = self.app.upgrade() else {
            return Empty.into_any_element();
        };
        app_ent.update(cx, |app, app_cx| {
            crate::ui::player_bar::render_player_bar(app, app_cx)
        })
    }
}

struct ArtworkRequestEntry {
    failed_at: Option<Instant>,
    panes: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailKey {
    Album {
        id: String,
        is_library: bool,
        title: String,
    },
    Playlist {
        id: String,
        is_library: bool,
        title: String,
    },
    Artist {
        id: String,
        is_library: bool,
        title: String,
    },
}

impl DetailKey {
    pub fn request_id(&self) -> String {
        match self {
            Self::Album { id, .. } => format!("album:{id}"),
            Self::Playlist { id, .. } => format!("playlist:{id}"),
            Self::Artist { id, .. } => format!("artist:{id}"),
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Album { title, .. }
            | Self::Playlist { title, .. }
            | Self::Artist { title, .. } => title,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavRoute {
    Home,
    NewReleases,
    Charts,
    Search,
    LibrarySongs,
    LibraryAlbums,
    LibraryArtists,
    Detail(DetailKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanelMode {
    Queue,
    Lyrics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusedInput {
    None,
    CatalogSearch,
    LibraryFilter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveDrag {
    None,
    Volume,
    Seek,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongSortField {
    Default,
    Title,
    Artist,
    Album,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlbumSortField {
    Default,
    Title,
    Artist,
    Year,
}

pub struct AppleMusicApp {
    pub focus_handle: FocusHandle,
    pub image_cache: Entity<LruImageCache>,
    pub sidebar_view: Entity<SidebarView>,
    pub main_area_view: Entity<MainAreaView>,
    pub right_panel_view: Entity<RightPanelView>,
    pub player_bar_view: Entity<PlayerBarView>,
    pub scale_factor: f32,

    pub cmd_tx: UnboundedSender<BackendCommand>,
    pub engine_status: EngineStatus,
    pub is_authorized: bool,
    pub storefront_id: String,
    pub preview_only: bool,
    pub connected_label: SharedString,
    pub playback: PlaybackSnapshot,
    pub last_time_sync: Instant,
    pub seek_grace_until: Option<Instant>,

    pub home: Arc<HomeFeed>,
    pub home_rev: u64,
    pub new_releases: Arc<NewReleasesFeed>,
    pub new_releases_rev: u64,
    pub charts: Arc<ChartsFeed>,
    pub charts_rev: u64,
    pub guest_recent_album_indices: Vec<usize>,
    pub search_results: Option<Arc<SearchResults>>,
    pub search_error: Option<String>,
    pub search_loading: bool,
    pub search_rev: u64,
    pub recent_searches: Vec<String>,
    pub recent_searches_rev: u64,

    pub library_songs: Arc<[Track]>,
    pub library_albums: Arc<[Album]>,
    pub library_artists: Arc<[Artist]>,
    pub library_playlists: Arc<[Playlist]>,
    pub library_catalog_song_ids: HashSet<SharedString>,
    pub library_catalog_album_ids: HashSet<SharedString>,
    pub filtered_song_indices: Vec<usize>,
    pub filtered_album_indices: Vec<usize>,
    pub filtered_artist_indices: Vec<usize>,
    songs_filter_dirty: bool,
    albums_filter_dirty: bool,
    artists_filter_dirty: bool,
    pub song_sort: (SongSortField, bool),
    pub album_sort: (AlbumSortField, bool),

    pub details_cache: HashMap<String, Arc<DetailContent>>,
    details_order: VecDeque<String>,
    pub detail_rev: u64,
    pub lyrics_by_track: HashMap<SharedString, Arc<TrackLyrics>>,
    lyrics_order: VecDeque<SharedString>,
    pub artwork_paths: HashMap<(u64, u32), Arc<Path>>,
    artwork_order: VecDeque<(u64, u32)>,
    artwork_requested: RefCell<HashMap<(u64, u32), ArtworkRequestEntry>>,

    pub nav_stack: Vec<NavRoute>,
    pub forward_stack: Vec<NavRoute>,
    pub active_route: NavRoute,
    pub right_panel: Option<RightPanelMode>,
    pub focused_input: FocusedInput,
    pub select_all_active: bool,
    pub search_query: String,
    pub library_filter: String,
    pub saved_unmuted_volume: f64,
    pub show_remaining_time: bool,
    pub notification: Option<(String, bool, Instant)>,
    pub last_window_title: String,
    pub title_dirty: bool,
    last_notified_lyric: Option<(SharedString, Option<usize>)>,

    pub playlists_scroll_handle: UniformListScrollHandle,
    pub songs_scroll_handle: UniformListScrollHandle,
    pub albums_scroll_handle: UniformListScrollHandle,
    pub artists_scroll_handle: UniformListScrollHandle,
    pub detail_scroll_handle: UniformListScrollHandle,
    pub queue_scroll_handle: UniformListScrollHandle,
    pub lyrics_scroll_handle: ScrollHandle,
    pub seek_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub volume_bar_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub active_drag: ActiveDrag,
    pub seek_drag_secs: Option<f64>,
    pub last_sent_volume: f64,

    tick_task: Option<Task<()>>,
    _event_task: Task<()>,
}

impl Focusable for AppleMusicApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl AppleMusicApp {
    pub fn new(backend: BackendHandle, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        let image_cache = LruImageCache::new(cx);
        let weak = cx.weak_entity();
        let sidebar_view = cx.new(|_| SidebarView { app: weak.clone() });
        let main_area_view = cx.new(|_| MainAreaView {
            app: weak.clone(),
            feed_cache: crate::ui::views::FeedListCache::default(),
        });
        let right_panel_view = cx.new(|_| RightPanelView {
            app: weak.clone(),
            last_lyric_scroll: None,
        });
        let player_bar_view = cx.new(|_| PlayerBarView { app: weak });

        let event_rx = backend.event_rx;
        let event_task = cx.spawn(async move |this, cx| {
            while let Ok(first) = event_rx.recv().await {
                let mut batch = vec![first];
                while let Ok(more) = event_rx.try_recv() {
                    batch.push(more);
                    if batch.len() >= 128 {
                        break;
                    }
                }
                let updated = this.update(cx, |app, cx| {
                    let mut mask = 0u8;
                    for ev in batch {
                        mask |= app.handle_backend_event(ev, cx);
                    }
                    app.sync_tick_task(cx);
                    app.notify_panes(mask, cx);
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        Self {
            focus_handle,
            image_cache,
            sidebar_view,
            main_area_view,
            right_panel_view,
            player_bar_view,
            scale_factor: 1.0,
            cmd_tx: backend.cmd_tx,
            engine_status: EngineStatus::Starting,
            is_authorized: false,
            storefront_id: "us".to_string(),
            preview_only: false,
            connected_label: SharedString::new_static("Starting engine…"),
            playback: PlaybackSnapshot::default(),
            last_time_sync: Instant::now(),
            seek_grace_until: None,
            home: Arc::new(HomeFeed::default()),
            home_rev: 0,
            new_releases: Arc::new(NewReleasesFeed::default()),
            new_releases_rev: 0,
            charts: Arc::new(ChartsFeed::default()),
            charts_rev: 0,
            guest_recent_album_indices: Vec::new(),
            search_results: None,
            search_error: None,
            search_loading: false,
            search_rev: 0,
            recent_searches: Vec::new(),
            recent_searches_rev: 0,
            library_songs: Arc::from([]),
            library_albums: Arc::from([]),
            library_artists: Arc::from([]),
            library_playlists: Arc::from([]),
            library_catalog_song_ids: HashSet::new(),
            library_catalog_album_ids: HashSet::new(),
            filtered_song_indices: Vec::new(),
            filtered_album_indices: Vec::new(),
            filtered_artist_indices: Vec::new(),
            songs_filter_dirty: true,
            albums_filter_dirty: true,
            artists_filter_dirty: true,
            song_sort: (SongSortField::Default, true),
            album_sort: (AlbumSortField::Default, true),
            details_cache: HashMap::new(),
            details_order: VecDeque::new(),
            detail_rev: 0,
            lyrics_by_track: HashMap::new(),
            lyrics_order: VecDeque::new(),
            artwork_paths: HashMap::new(),
            artwork_order: VecDeque::new(),
            artwork_requested: RefCell::new(HashMap::new()),
            nav_stack: Vec::new(),
            forward_stack: Vec::new(),
            active_route: NavRoute::Home,
            right_panel: None,
            focused_input: FocusedInput::None,
            select_all_active: false,
            search_query: String::new(),
            library_filter: String::new(),
            saved_unmuted_volume: 0.75,
            show_remaining_time: false,
            notification: None,
            last_window_title: "Apple Music".to_string(),
            title_dirty: false,
            last_notified_lyric: None,
            playlists_scroll_handle: UniformListScrollHandle::default(),
            songs_scroll_handle: UniformListScrollHandle::default(),
            albums_scroll_handle: UniformListScrollHandle::default(),
            artists_scroll_handle: UniformListScrollHandle::default(),
            detail_scroll_handle: UniformListScrollHandle::default(),
            queue_scroll_handle: UniformListScrollHandle::default(),
            lyrics_scroll_handle: ScrollHandle::default(),
            seek_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            volume_bar_bounds: Rc::new(Cell::new(Bounds::default())),
            active_drag: ActiveDrag::None,
            seek_drag_secs: None,
            last_sent_volume: 0.75,
            tick_task: None,
            _event_task: event_task,
        }
    }

    pub fn thumb_art_size(&self) -> u32 {
        if self.scale_factor > 1.25 { 128 } else { 96 }
    }

    pub fn card_art_size(&self) -> u32 {
        if self.scale_factor > 1.25 { 300 } else { 200 }
    }

    pub fn notify_panes(&self, mask: u8, cx: &mut Context<Self>) {
        if mask & DirtyPanes::SIDEBAR != 0 {
            self.sidebar_view.update(cx, |_, view_cx| view_cx.notify());
        }
        if mask & DirtyPanes::MAIN != 0 {
            self.main_area_view.update(cx, |_, view_cx| view_cx.notify());
        }
        if (mask & DirtyPanes::RIGHT_PANEL != 0) && self.right_panel.is_some() {
            self.right_panel_view
                .update(cx, |_, view_cx| view_cx.notify());
        }
        if mask & DirtyPanes::PLAYER_BAR != 0 {
            self.player_bar_view
                .update(cx, |_, view_cx| view_cx.notify());
        }
        if mask & DirtyPanes::ROOT != 0 {
            cx.notify();
        }
    }

    fn sync_tick_task(&mut self, cx: &mut Context<Self>) {
        let needed = self.playback.state.is_playing() || self.notification.is_some();
        if needed && self.tick_task.is_none() {
            self.tick_task = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let keep = this.update(cx, |app, cx| app.on_tick(cx));
                    match keep {
                        Ok(true) => {}
                        Ok(false) => {
                            let _ = this.update(cx, |app, _| {
                                app.tick_task = None;
                            });
                            break;
                        }
                        Err(_) => break,
                    }
                }
            }));
        } else if !needed {
            self.tick_task = None;
        }
    }

    fn on_tick(&mut self, cx: &mut Context<Self>) -> bool {
        let mut mask = 0u8;
        if self.playback.state.is_playing()
            && self.last_time_sync.elapsed() >= Duration::from_millis(220)
        {
            mask |= DirtyPanes::PLAYER_BAR;
            if self.right_panel == Some(RightPanelMode::Lyrics)
                && self.check_active_lyric_changed()
            {
                mask |= DirtyPanes::RIGHT_PANEL;
            }
        }
        if let Some((_, is_err, set_at)) = &self.notification {
            let ttl = if *is_err {
                Duration::from_secs(7)
            } else {
                Duration::from_secs(4)
            };
            if set_at.elapsed() >= ttl {
                self.notification = None;
                mask |= DirtyPanes::MAIN;
            }
        }
        if mask != 0 {
            self.notify_panes(mask, cx);
        }
        self.playback.state.is_playing() || self.notification.is_some()
    }

    fn check_active_lyric_changed(&mut self) -> bool {
        let Some(track) = &self.playback.now_playing else {
            return false;
        };
        let key = track.effective_play_id();
        let Some(lyrics) = self.lyrics_by_track.get(key) else {
            return false;
        };
        let active = active_lyric_index(&lyrics.lines, lyrics.is_synced, self.current_playback_secs());
        let changed = self
            .last_notified_lyric
            .as_ref()
            .is_none_or(|(k, prev)| k.as_str() != key || *prev != active);
        if changed {
            self.last_notified_lyric = Some((SharedString::from(key), active));
        }
        changed
    }

    fn update_connected_label(&mut self) {
        let next = match &self.engine_status {
            EngineStatus::Starting => SharedString::new_static("Starting engine…"),
            EngineStatus::Ready => {
                if self.is_authorized {
                    SharedString::from(format!("Connected · {}", self.storefront_id.to_uppercase()))
                } else {
                    SharedString::new_static("Preview mode · Guest")
                }
            }
            EngineStatus::SigningIn => SharedString::new_static("Signing in…"),
            EngineStatus::Error(err) => SharedString::from(format!("Error: {err}")),
        };
        self.connected_label = next;
    }

    fn persist_ui_prefs(&self) {
        let route_key = route_to_pref_str(&self.active_route)
            .unwrap_or("home")
            .to_string();
        let panel_key = match self.right_panel {
            Some(RightPanelMode::Queue) => "queue",
            Some(RightPanelMode::Lyrics) => "lyrics",
            None => "none",
        }
        .to_string();
        let _ = self.cmd_tx.send(BackendCommand::SaveUiPrefs {
            last_route: route_key,
            right_panel: panel_key,
        });
    }

    fn handle_backend_event(&mut self, ev: BackendEvent, _cx: &mut Context<Self>) -> u8 {
        match ev {
            BackendEvent::EngineStatus(status) => {
                self.engine_status = status;
                self.update_connected_label();
                DirtyPanes::SIDEBAR
            }
            BackendEvent::AuthChanged {
                is_authorized,
                storefront_id,
                preview_only,
            } => {
                self.is_authorized = is_authorized;
                self.storefront_id = storefront_id;
                self.preview_only = preview_only;
                self.update_connected_label();
                DirtyPanes::SIDEBAR
                    | DirtyPanes::MAIN
                    | DirtyPanes::RIGHT_PANEL
                    | DirtyPanes::PLAYER_BAR
            }
            BackendEvent::PreferencesLoaded(prefs) => {
                if let Some(v) = prefs.volume {
                    self.playback.volume = v;
                    self.last_sent_volume = v;
                }
                if let Some(u) = prefs.unmuted_volume {
                    self.saved_unmuted_volume = u;
                }
                if let Some(shuf) = prefs.shuffle {
                    self.playback.shuffle = if shuf {
                        crate::model::ShuffleMode::Songs
                    } else {
                        crate::model::ShuffleMode::Off
                    };
                }
                if let Some(rep) = prefs.repeat {
                    self.playback.repeat = rep;
                }
                if let Some(sf) = prefs.storefront_id {
                    self.storefront_id = sf;
                }
                if self.active_route == NavRoute::Home
                    && self.nav_stack.is_empty()
                    && let Some(route_str) = prefs.last_route.as_deref()
                    && let Some(restored) = pref_str_to_route(route_str)
                {
                    self.active_route = restored;
                }
                if self.right_panel.is_none()
                    && let Some(panel_str) = prefs.right_panel.as_deref()
                {
                    self.right_panel = match panel_str {
                        "queue" => Some(RightPanelMode::Queue),
                        "lyrics" => Some(RightPanelMode::Lyrics),
                        _ => None,
                    };
                }
                self.update_connected_label();
                DirtyPanes::ALL
            }
            BackendEvent::PlaybackUpdated(mut snap) => {
                if self.active_drag == ActiveDrag::Volume {
                    snap.volume = self.playback.volume;
                } else if snap.volume > 0.01 {
                    self.saved_unmuted_volume = snap.volume;
                }
                let track_changed = self.playback.now_playing.as_ref().map(|t| t.effective_play_id())
                    != snap.now_playing.as_ref().map(|t| t.effective_play_id());
                let title_or_artist_changed = self
                    .playback
                    .now_playing
                    .as_ref()
                    .map(|t| (&t.title, &t.artist))
                    != snap.now_playing.as_ref().map(|t| (&t.title, &t.artist));
                if title_or_artist_changed {
                    self.title_dirty = true;
                }
                self.playback = snap;
                self.last_time_sync = Instant::now();
                let mut mask = DirtyPanes::PLAYER_BAR | DirtyPanes::RIGHT_PANEL;
                if track_changed {
                    self.last_notified_lyric = None;
                    mask |= DirtyPanes::MAIN;
                }
                mask
            }
            BackendEvent::PlaybackTimeUpdated {
                current_time_secs,
                duration_secs,
            } => {
                if let Some(until) = self.seek_grace_until
                    && Instant::now() < until
                    && (current_time_secs - self.current_playback_secs()).abs() > 1.5
                {
                    return 0;
                }
                self.seek_grace_until = None;
                self.playback.current_time_secs = current_time_secs;
                if duration_secs > 0.0 {
                    self.playback.duration_secs = duration_secs;
                }
                self.last_time_sync = Instant::now();
                let mut mask = DirtyPanes::PLAYER_BAR;
                if self.right_panel == Some(RightPanelMode::Lyrics)
                    && self.check_active_lyric_changed()
                {
                    mask |= DirtyPanes::RIGHT_PANEL;
                }
                mask
            }
            BackendEvent::PlaybackVolumeUpdated(vol) => {
                if self.active_drag != ActiveDrag::Volume {
                    self.playback.volume = vol;
                    if vol > 0.01 {
                        self.saved_unmuted_volume = vol;
                    }
                    DirtyPanes::PLAYER_BAR
                } else {
                    0
                }
            }
            BackendEvent::HomeLoaded(home) => {
                self.home = home;
                self.home_rev = self.home_rev.wrapping_add(1);
                if self.active_route == NavRoute::Home {
                    DirtyPanes::MAIN
                } else {
                    0
                }
            }
            BackendEvent::NewReleasesLoaded(feed) => {
                self.new_releases = feed;
                self.new_releases_rev = self.new_releases_rev.wrapping_add(1);
                if self.active_route == NavRoute::NewReleases {
                    DirtyPanes::MAIN
                } else {
                    0
                }
            }
            BackendEvent::ChartsLoaded(charts) => {
                let mut indices: Vec<usize> = (0..charts.albums.len()).collect();
                indices.sort_by(|&a, &b| {
                    compare_albums_by_release_desc(&charts.albums[a], &charts.albums[b])
                });
                self.guest_recent_album_indices = indices;
                self.charts = charts;
                self.charts_rev = self.charts_rev.wrapping_add(1);
                if matches!(
                    self.active_route,
                    NavRoute::Home | NavRoute::NewReleases | NavRoute::Charts
                ) {
                    DirtyPanes::MAIN
                } else {
                    0
                }
            }
            BackendEvent::SearchCompleted(res) => {
                self.search_loading = false;
                self.search_error = None;
                self.search_results = Some(res);
                self.search_rev = self.search_rev.wrapping_add(1);
                DirtyPanes::SIDEBAR | DirtyPanes::MAIN
            }
            BackendEvent::SearchFailed(err) => {
                self.search_loading = false;
                self.search_error = Some(err);
                self.search_rev = self.search_rev.wrapping_add(1);
                DirtyPanes::SIDEBAR | DirtyPanes::MAIN
            }
            BackendEvent::LibrarySongsLoaded(songs) => {
                self.library_catalog_song_ids.clear();
                for s in songs.iter() {
                    if let Some(cat) = s.effective_catalog_id() {
                        self.library_catalog_song_ids
                            .insert(SharedString::from(cat));
                    }
                }
                self.library_songs = songs;
                self.songs_filter_dirty = true;
                if self.active_route == NavRoute::LibrarySongs {
                    self.ensure_library_filtered_for(&NavRoute::LibrarySongs);
                }
                DirtyPanes::MAIN | DirtyPanes::PLAYER_BAR
            }
            BackendEvent::LibraryAlbumsLoaded(albums) => {
                self.library_catalog_album_ids.clear();
                for a in albums.iter() {
                    if let Some(cat) = &a.catalog_id {
                        self.library_catalog_album_ids.insert(cat.clone());
                    }
                }
                self.library_albums = albums;
                self.albums_filter_dirty = true;
                if self.active_route == NavRoute::LibraryAlbums {
                    self.ensure_library_filtered_for(&NavRoute::LibraryAlbums);
                }
                DirtyPanes::MAIN
            }
            BackendEvent::LibraryArtistsLoaded(artists) => {
                self.library_artists = artists;
                self.artists_filter_dirty = true;
                if self.active_route == NavRoute::LibraryArtists {
                    self.ensure_library_filtered_for(&NavRoute::LibraryArtists);
                }
                DirtyPanes::MAIN
            }
            BackendEvent::LibraryPlaylistsLoaded(playlists) => {
                self.library_playlists = playlists;
                DirtyPanes::SIDEBAR
            }
            BackendEvent::DetailLoaded { request_id, detail } => {
                self.insert_detail_cache(request_id, detail);
                self.detail_rev = self.detail_rev.wrapping_add(1);
                if matches!(self.active_route, NavRoute::Detail(_)) {
                    DirtyPanes::MAIN
                } else {
                    0
                }
            }
            BackendEvent::LyricsLoaded(lyrics) => {
                let key = lyrics.track_id.clone();
                self.insert_lyrics_cache(key, lyrics);
                self.last_notified_lyric = None;
                if self.right_panel == Some(RightPanelMode::Lyrics) {
                    DirtyPanes::RIGHT_PANEL
                } else {
                    0
                }
            }
            BackendEvent::ArtworkReady { hash, size, path } => {
                let pair = (hash, size);
                let panes = self
                    .artwork_requested
                    .borrow_mut()
                    .remove(&pair)
                    .map(|e| e.panes)
                    .unwrap_or(
                        DirtyPanes::SIDEBAR
                            | DirtyPanes::MAIN
                            | DirtyPanes::RIGHT_PANEL
                            | DirtyPanes::PLAYER_BAR,
                    );
                self.insert_artwork_path(pair, path);
                panes
            }
            BackendEvent::ArtworkFailed { hash, size } => {
                let pair = (hash, size);
                let mut reqs = self.artwork_requested.borrow_mut();
                if let Some(entry) = reqs.get_mut(&pair) {
                    entry.failed_at = Some(Instant::now());
                } else if reqs.len() < MAX_ARTWORK_PATH_ENTRIES {
                    reqs.insert(
                        pair,
                        ArtworkRequestEntry {
                            failed_at: Some(Instant::now()),
                            panes: 0,
                        },
                    );
                }
                0
            }
            BackendEvent::Notification { message, is_error } => {
                self.notification = Some((message, is_error, Instant::now()));
                DirtyPanes::MAIN
            }
            BackendEvent::RaiseWindowRequested => {
                _cx.activate(true);
                0
            }
            BackendEvent::QuitRequested => {
                _cx.quit();
                0
            }
        }
    }

    fn insert_detail_cache(&mut self, key: String, detail: Arc<DetailContent>) {
        if !self.details_cache.contains_key(&key) {
            while self.details_cache.len() >= MAX_DETAILS_CACHE_ENTRIES {
                if let Some(oldest) = self.details_order.pop_front() {
                    self.details_cache.remove(&oldest);
                } else {
                    break;
                }
            }
            self.details_order.push_back(key.clone());
        }
        self.details_cache.insert(key, detail);
    }

    fn insert_lyrics_cache(&mut self, key: SharedString, lyrics: Arc<TrackLyrics>) {
        if !self.lyrics_by_track.contains_key(&key) {
            while self.lyrics_by_track.len() >= MAX_LYRICS_CACHE_ENTRIES {
                if let Some(oldest) = self.lyrics_order.pop_front() {
                    self.lyrics_by_track.remove(&oldest);
                } else {
                    break;
                }
            }
            self.lyrics_order.push_back(key.clone());
        }
        self.lyrics_by_track.insert(key, lyrics);
    }

    fn insert_artwork_path(&mut self, pair: (u64, u32), path: Arc<Path>) {
        if !self.artwork_paths.contains_key(&pair) {
            while self.artwork_paths.len() >= MAX_ARTWORK_PATH_ENTRIES {
                if let Some(oldest) = self.artwork_order.pop_front() {
                    self.artwork_paths.remove(&oldest);
                } else {
                    break;
                }
            }
            self.artwork_order.push_back(pair);
        }
        self.artwork_paths.insert(pair, path);
    }

    pub fn set_notification(&mut self, msg: &str, is_error: bool, cx: &mut Context<Self>) {
        self.notification = Some((msg.to_string(), is_error, Instant::now()));
        self.sync_tick_task(cx);
        self.notify_panes(DirtyPanes::MAIN, cx);
    }

    pub fn artwork_for(&self, url: Option<&str>, size: u32, pane: u8) -> Option<Arc<Path>> {
        let url = url?.trim();
        if url.is_empty() {
            return None;
        }
        let bucket = effective_artwork_bucket(url, size);
        let hash = artwork_cache_key_u64(url, bucket);
        let pair = (hash, bucket);
        if let Some(path) = self.artwork_paths.get(&pair) {
            return Some(Arc::clone(path));
        }

        let mut reqs = self.artwork_requested.borrow_mut();
        if reqs.len() >= MAX_ARTWORK_PATH_ENTRIES {
            reqs.retain(|_, v| v.failed_at.is_none_or(|t| t.elapsed() < Duration::from_secs(30)));
            if reqs.len() >= MAX_ARTWORK_PATH_ENTRIES {
                reqs.clear();
            }
        }
        match reqs.get_mut(&pair) {
            None => {
                reqs.insert(
                    pair,
                    ArtworkRequestEntry {
                        failed_at: None,
                        panes: pane,
                    },
                );
                let _ = self.cmd_tx.send(BackendCommand::RequestArtwork {
                    url: url.to_string(),
                    size: bucket,
                });
            }
            Some(entry) => {
                entry.panes |= pane;
                if let Some(failed_at) = entry.failed_at
                    && failed_at.elapsed() >= Duration::from_secs(30)
                {
                    entry.failed_at = None;
                    let _ = self.cmd_tx.send(BackendCommand::RequestArtwork {
                        url: url.to_string(),
                        size: bucket,
                    });
                }
            }
        }
        None
    }

    pub fn current_playback_secs(&self) -> f64 {
        let base = self.playback.current_time_secs;
        let dur = self.playback.duration_secs;
        let val = if self.playback.state.is_playing() {
            base + self.last_time_sync.elapsed().as_secs_f64()
        } else {
            base
        };
        if dur > 0.0 {
            val.clamp(0.0, dur)
        } else {
            val.max(0.0)
        }
    }

    pub fn navigate_to(&mut self, route: NavRoute, cx: &mut Context<Self>) {
        if route == NavRoute::NewReleases && self.is_authorized && self.new_releases.is_empty() {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchNewReleases { force: false });
        }
        let is_detail = matches!(route, NavRoute::Detail(_));
        let changed = history_navigate(
            &mut self.active_route,
            &mut self.nav_stack,
            &mut self.forward_stack,
            route,
        );
        if changed {
            if is_detail {
                self.detail_scroll_handle = UniformListScrollHandle::default();
            } else {
                self.persist_ui_prefs();
            }
            let route_now = self.active_route.clone();
            self.ensure_library_filtered_for(&route_now);
            let mut mask = DirtyPanes::MAIN | DirtyPanes::SIDEBAR;
            if self.focused_input == FocusedInput::CatalogSearch {
                mask |= DirtyPanes::SIDEBAR;
            }
            self.focused_input = FocusedInput::None;
            self.select_all_active = false;
            self.notify_panes(mask, cx);
        } else if self.focused_input != FocusedInput::None {
            let was_search = self.focused_input == FocusedInput::CatalogSearch;
            let was_filter = self.focused_input == FocusedInput::LibraryFilter;
            self.focused_input = FocusedInput::None;
            self.select_all_active = false;
            let mut mask = 0u8;
            if was_search {
                mask |= DirtyPanes::SIDEBAR;
            }
            if was_filter {
                mask |= DirtyPanes::MAIN;
            }
            self.notify_panes(mask, cx);
        }
    }

    pub fn go_back(&mut self, cx: &mut Context<Self>) {
        if history_back(
            &mut self.active_route,
            &mut self.nav_stack,
            &mut self.forward_stack,
        ) {
            self.focused_input = FocusedInput::None;
            self.select_all_active = false;
            let route_now = self.active_route.clone();
            self.ensure_library_filtered_for(&route_now);
            if !matches!(self.active_route, NavRoute::Detail(_)) {
                self.persist_ui_prefs();
            }
            self.notify_panes(DirtyPanes::MAIN | DirtyPanes::SIDEBAR, cx);
        }
    }

    pub fn go_forward(&mut self, cx: &mut Context<Self>) {
        if history_forward(
            &mut self.active_route,
            &mut self.nav_stack,
            &mut self.forward_stack,
        ) {
            self.focused_input = FocusedInput::None;
            self.select_all_active = false;
            let route_now = self.active_route.clone();
            self.ensure_library_filtered_for(&route_now);
            if !matches!(self.active_route, NavRoute::Detail(_)) {
                self.persist_ui_prefs();
            }
            self.notify_panes(DirtyPanes::MAIN | DirtyPanes::SIDEBAR, cx);
        }
    }

    pub fn open_album(
        &mut self,
        id: String,
        is_library: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let key = DetailKey::Album {
            id: id.clone(),
            is_library,
            title,
        };
        let req_id = key.request_id();
        if !self.details_cache.contains_key(&req_id) {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchAlbumDetail { id, is_library });
        }
        self.navigate_to(NavRoute::Detail(key), cx);
    }

    pub fn open_playlist(
        &mut self,
        id: String,
        is_library: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let key = DetailKey::Playlist {
            id: id.clone(),
            is_library,
            title,
        };
        let req_id = key.request_id();
        if !self.details_cache.contains_key(&req_id) {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchPlaylistDetail { id, is_library });
        }
        self.navigate_to(NavRoute::Detail(key), cx);
    }

    pub fn open_artist(
        &mut self,
        id: String,
        is_library: bool,
        title: String,
        cx: &mut Context<Self>,
    ) {
        let key = DetailKey::Artist {
            id: id.clone(),
            is_library,
            title,
        };
        let req_id = key.request_id();
        if !self.details_cache.contains_key(&req_id) {
            let _ = self
                .cmd_tx
                .send(BackendCommand::FetchArtistDetail { id, is_library });
        }
        self.navigate_to(NavRoute::Detail(key), cx);
    }

    pub fn open_track_album(&mut self, track: &Track, cx: &mut Context<Self>) {
        if let Some(aid) = &track.album_id
            && !aid.is_empty()
        {
            let is_lib = aid.starts_with("l.");
            self.open_album(aid.to_string(), is_lib, track.album.to_string(), cx);
            return;
        }
        let target_album = track.album.trim();
        let target_artist = track.artist.trim();
        if !target_album.is_empty()
            && let Some(found) = self
                .library_albums
                .iter()
                .find(|a| {
                    a.name.eq_ignore_ascii_case(target_album)
                        && (target_artist.is_empty() || a.artist.eq_ignore_ascii_case(target_artist))
                })
                .or_else(|| {
                    self.library_albums
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(target_album))
                })
        {
            let id = found.id.to_string();
            let is_lib = found.is_library;
            let name = found.name.to_string();
            self.open_album(id, is_lib, name, cx);
            return;
        }
        if !target_album.is_empty() {
            self.search_query = format!("{target_album} {}", track.artist)
                .trim()
                .to_string();
            self.trigger_catalog_search(cx);
        }
    }

    pub fn open_track_artist(&mut self, track: &Track, cx: &mut Context<Self>) {
        if let Some(aid) = &track.artist_id
            && !aid.is_empty()
        {
            let is_lib = aid.starts_with("r.");
            self.open_artist(aid.to_string(), is_lib, track.artist.to_string(), cx);
            return;
        }
        let target_artist = track.artist.trim();
        if !target_artist.is_empty()
            && let Some(found) = self
                .library_artists
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(target_artist))
        {
            let name = found.name.to_string();
            if let Some(cat_id) = &found.catalog_id {
                self.open_artist(cat_id.to_string(), false, name, cx);
            } else {
                self.open_artist(found.id.to_string(), found.is_library, name, cx);
            }
            return;
        }
        if !target_artist.is_empty() {
            self.search_query = target_artist.to_string();
            self.trigger_catalog_search(cx);
        }
    }

    pub fn play_track_list(&self, tracks: &[Track], start_index: usize, shuffle: Option<bool>) {
        if tracks.is_empty() {
            return;
        }
        const MAX_QUEUE_WINDOW: usize = 250;
        let use_shuffle = shuffle.unwrap_or_else(|| self.playback.shuffle.is_on());
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u64;
        let (indices, adj_index) = compute_queue_selection(
            tracks.len(),
            Some(start_index),
            use_shuffle,
            MAX_QUEUE_WINDOW,
            seed,
        );
        let play_ids: Vec<String> = indices
            .into_iter()
            .filter_map(|i| tracks.get(i))
            .map(|t| t.effective_play_id().to_string())
            .collect();

        let _ = self.cmd_tx.send(BackendCommand::PlayTracks {
            play_ids,
            start_index: adj_index,
            shuffle,
        });
    }

    pub fn play_filtered_library_songs(
        &self,
        start_vis_idx: Option<usize>,
        shuffle: Option<bool>,
    ) {
        let len = self.filtered_song_indices.len();
        if len == 0 {
            return;
        }
        const MAX_QUEUE_WINDOW: usize = 250;
        let use_shuffle = shuffle.unwrap_or_else(|| self.playback.shuffle.is_on());
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let (vis_indices, adj_index) =
            compute_queue_selection(len, start_vis_idx, use_shuffle, MAX_QUEUE_WINDOW, seed);
        let play_ids: Vec<String> = vis_indices
            .into_iter()
            .filter_map(|vis| self.filtered_song_indices.get(vis).copied())
            .filter_map(|song_idx| self.library_songs.get(song_idx))
            .map(|t| t.effective_play_id().to_string())
            .collect();
        if play_ids.is_empty() {
            return;
        }

        let _ = self.cmd_tx.send(BackendCommand::PlayTracks {
            play_ids,
            start_index: adj_index,
            shuffle,
        });
    }

    pub fn play_container(&self, kind: ContainerKind, id: String, shuffle: Option<bool>) {
        let _ = self
            .cmd_tx
            .send(BackendCommand::PlayContainer { kind, id, shuffle });
    }

    pub fn toggle_right_panel(&mut self, mode: RightPanelMode, cx: &mut Context<Self>) {
        let was_some = self.right_panel.is_some();
        if self.right_panel == Some(mode) {
            self.right_panel = None;
        } else {
            self.right_panel = Some(mode);
            if mode == RightPanelMode::Queue && !self.playback.queue.is_empty() {
                self.queue_scroll_handle
                    .scroll_to_item(self.playback.queue_position, ScrollStrategy::Center);
            }
            if mode == RightPanelMode::Lyrics {
                self.right_panel_view.update(cx, |rp, _| {
                    rp.last_lyric_scroll = None;
                });
                self.last_notified_lyric = None;
            }
        }
        let is_some = self.right_panel.is_some();
        self.persist_ui_prefs();
        let mut mask = DirtyPanes::PLAYER_BAR;
        if was_some != is_some {
            mask |= DirtyPanes::ROOT | DirtyPanes::MAIN;
        }
        if is_some {
            mask |= DirtyPanes::RIGHT_PANEL;
        }
        self.notify_panes(mask, cx);
    }

    pub fn set_volume(&mut self, vol: f64, cx: &mut Context<Self>) {
        let clamped = vol.clamp(0.0, 1.0);
        if clamped > 0.01 {
            self.saved_unmuted_volume = clamped;
        }
        self.playback.volume = clamped;
        self.last_sent_volume = clamped;
        let _ = self.cmd_tx.send(BackendCommand::SetVolume(clamped));
        self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
    }

    pub fn begin_volume_drag(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        self.active_drag = ActiveDrag::Volume;
        if let Some(vol) = slider_fraction(mouse_x, self.volume_bar_bounds.get()) {
            self.set_volume(vol, cx);
        } else {
            self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
        }
    }

    pub fn begin_seek_drag(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        if self.playback.duration_secs <= 0.0 {
            return;
        }
        self.active_drag = ActiveDrag::Seek;
        if let Some(frac) = slider_fraction(mouse_x, self.seek_bar_bounds.get()) {
            self.seek_drag_secs = Some(frac * self.playback.duration_secs);
            self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
        }
    }

    pub fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_drag == ActiveDrag::None {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_drag(cx);
            return;
        }
        match self.active_drag {
            ActiveDrag::Volume => {
                if let Some(vol) = slider_fraction(ev.position.x, self.volume_bar_bounds.get()) {
                    self.playback.volume = vol;
                    if vol > 0.01 {
                        self.saved_unmuted_volume = vol;
                    }
                    if (vol - self.last_sent_volume).abs() >= 0.015 || vol == 0.0 || vol == 1.0 {
                        self.last_sent_volume = vol;
                        let _ = self.cmd_tx.send(BackendCommand::SetVolume(vol));
                    }
                    self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
                }
            }
            ActiveDrag::Seek => {
                if self.playback.duration_secs > 0.0
                    && let Some(frac) = slider_fraction(ev.position.x, self.seek_bar_bounds.get())
                {
                    self.seek_drag_secs = Some(frac * self.playback.duration_secs);
                    self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
                }
            }
            ActiveDrag::None => {}
        }
    }

    pub fn finish_drag(&mut self, cx: &mut Context<Self>) {
        match self.active_drag {
            ActiveDrag::Volume => {
                let vol = self.playback.volume.clamp(0.0, 1.0);
                if (vol - self.last_sent_volume).abs() > 0.001 {
                    self.last_sent_volume = vol;
                    let _ = self.cmd_tx.send(BackendCommand::SetVolume(vol));
                }
                self.active_drag = ActiveDrag::None;
                self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
            }
            ActiveDrag::Seek => {
                self.active_drag = ActiveDrag::None;
                if let Some(target) = self.seek_drag_secs.take() {
                    self.seek_to_optimistic(target);
                }
                self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
            }
            ActiveDrag::None => {}
        }
    }

    pub fn seek_to_optimistic(&mut self, target: f64) {
        let clamped = if self.playback.duration_secs > 0.0 {
            target.clamp(0.0, self.playback.duration_secs)
        } else {
            target.max(0.0)
        };
        self.playback.current_time_secs = clamped;
        self.last_time_sync = Instant::now();
        self.seek_grace_until = Some(Instant::now() + Duration::from_millis(450));
        self.last_notified_lyric = None;
        let _ = self.cmd_tx.send(BackendCommand::Seek(clamped));
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.playback.volume > 0.01 {
            self.saved_unmuted_volume = self.playback.volume;
            self.set_volume(0.0, cx);
        } else {
            let restore = if self.saved_unmuted_volume > 0.05 {
                self.saved_unmuted_volume
            } else {
                0.75
            };
            self.set_volume(restore, cx);
        }
    }

    pub fn set_song_sort(&mut self, field: SongSortField, cx: &mut Context<Self>) {
        if field == SongSortField::Default {
            self.song_sort = (SongSortField::Default, true);
        } else if self.song_sort.0 == field {
            self.song_sort.1 = !self.song_sort.1;
        } else {
            self.song_sort = (field, true);
        }
        self.songs_filter_dirty = true;
        self.ensure_library_filtered_for(&NavRoute::LibrarySongs);
        self.songs_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
        self.notify_panes(DirtyPanes::MAIN, cx);
    }

    pub fn set_album_sort(&mut self, field: AlbumSortField, cx: &mut Context<Self>) {
        if field == AlbumSortField::Default {
            self.album_sort = (AlbumSortField::Default, true);
        } else if self.album_sort.0 == field {
            self.album_sort.1 = !self.album_sort.1;
        } else {
            let default_asc = field != AlbumSortField::Year;
            self.album_sort = (field, default_asc);
        }
        self.albums_filter_dirty = true;
        self.ensure_library_filtered_for(&NavRoute::LibraryAlbums);
        self.albums_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
        self.notify_panes(DirtyPanes::MAIN, cx);
    }

    pub fn mark_library_filter_changed(&mut self) {
        self.songs_filter_dirty = true;
        self.albums_filter_dirty = true;
        self.artists_filter_dirty = true;
        let route_now = self.active_route.clone();
        self.ensure_library_filtered_for(&route_now);
        match route_now {
            NavRoute::LibrarySongs => self
                .songs_scroll_handle
                .scroll_to_item(0, ScrollStrategy::Top),
            NavRoute::LibraryAlbums => self
                .albums_scroll_handle
                .scroll_to_item(0, ScrollStrategy::Top),
            NavRoute::LibraryArtists => self
                .artists_scroll_handle
                .scroll_to_item(0, ScrollStrategy::Top),
            _ => {}
        }
    }

    pub fn ensure_library_filtered_for(&mut self, route: &NavRoute) {
        match route {
            NavRoute::LibrarySongs if self.songs_filter_dirty => {
                let q = self.library_filter.trim().to_lowercase();
                let (field, asc) = self.song_sort;
                self.filtered_song_indices =
                    filter_and_sort_song_indices(&self.library_songs, &q, field, asc);
                self.songs_filter_dirty = false;
            }
            NavRoute::LibraryAlbums if self.albums_filter_dirty => {
                let q = self.library_filter.trim().to_lowercase();
                let (field, asc) = self.album_sort;
                self.filtered_album_indices =
                    filter_and_sort_album_indices(&self.library_albums, &q, field, asc);
                self.albums_filter_dirty = false;
            }
            NavRoute::LibraryArtists if self.artists_filter_dirty => {
                let q = self.library_filter.trim().to_lowercase();
                self.filtered_artist_indices = filter_artist_indices(&self.library_artists, &q);
                self.artists_filter_dirty = false;
            }
            _ => {}
        }
    }

    pub fn trigger_catalog_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search_loading = true;
        self.search_error = None;
        self.recent_searches.retain(|prev| !prev.eq_ignore_ascii_case(&q));
        self.recent_searches.insert(0, q.clone());
        self.recent_searches.truncate(8);
        self.recent_searches_rev = self.recent_searches_rev.wrapping_add(1);
        self.search_rev = self.search_rev.wrapping_add(1);
        let _ = self.cmd_tx.send(BackendCommand::Search(q));
        self.navigate_to(NavRoute::Search, cx);
    }

    fn delete_last_word_in_focused(&mut self) {
        let pop_word = |s: &mut String| {
            while let Some(last) = s.chars().next_back()
                && last.is_whitespace()
            {
                s.pop();
            }
            while let Some(last) = s.chars().next_back()
                && !last.is_whitespace()
            {
                s.pop();
            }
        };
        match self.focused_input {
            FocusedInput::CatalogSearch => pop_word(&mut self.search_query),
            FocusedInput::LibraryFilter => {
                pop_word(&mut self.library_filter);
                self.mark_library_filter_changed();
            }
            FocusedInput::None => {}
        }
    }

    fn active_input_mut(&mut self) -> Option<&mut String> {
        match self.focused_input {
            FocusedInput::CatalogSearch => Some(&mut self.search_query),
            FocusedInput::LibraryFilter => Some(&mut self.library_filter),
            FocusedInput::None => None,
        }
    }

    fn focused_input_pane_mask(&self) -> u8 {
        match self.focused_input {
            FocusedInput::CatalogSearch => DirtyPanes::SIDEBAR,
            FocusedInput::LibraryFilter => DirtyPanes::MAIN,
            FocusedInput::None => 0,
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;

        if key == "escape" {
            if self.focused_input != FocusedInput::None {
                let mask = self.focused_input_pane_mask();
                self.focused_input = FocusedInput::None;
                self.select_all_active = false;
                self.notify_panes(mask, cx);
            } else if self.right_panel.is_some() {
                self.right_panel = None;
                self.persist_ui_prefs();
                self.notify_panes(DirtyPanes::ROOT | DirtyPanes::MAIN | DirtyPanes::PLAYER_BAR, cx);
            } else if !self.nav_stack.is_empty() {
                self.go_back(cx);
            }
            return;
        }

        if mods.control && key == "k" {
            let prev = self.focused_input_pane_mask();
            self.focused_input = FocusedInput::CatalogSearch;
            self.select_all_active = false;
            self.notify_panes(DirtyPanes::SIDEBAR | prev, cx);
            return;
        }

        if mods.control && key == "f" {
            let prev = self.focused_input_pane_mask();
            let on_library = matches!(
                self.active_route,
                NavRoute::LibrarySongs | NavRoute::LibraryAlbums | NavRoute::LibraryArtists
            );
            self.focused_input = if on_library {
                FocusedInput::LibraryFilter
            } else {
                FocusedInput::CatalogSearch
            };
            self.select_all_active = false;
            self.notify_panes(self.focused_input_pane_mask() | prev, cx);
            return;
        }

        if mods.alt && key == "left" {
            self.go_back(cx);
            return;
        }

        if mods.alt && key == "right" {
            self.go_forward(cx);
            return;
        }

        if mods.control && !mods.alt && !mods.shift {
            let quick_route = match key {
                "1" => Some(NavRoute::Home),
                "2" => Some(NavRoute::NewReleases),
                "3" => Some(NavRoute::Charts),
                "4" => Some(NavRoute::Search),
                "5" => Some(NavRoute::LibrarySongs),
                "6" => Some(NavRoute::LibraryAlbums),
                "7" => Some(NavRoute::LibraryArtists),
                _ => None,
            };
            if let Some(route) = quick_route {
                self.navigate_to(route, cx);
                return;
            }
        }

        if self.focused_input != FocusedInput::None {
            let pane_mask = self.focused_input_pane_mask();
            if mods.control && key == "a" {
                self.select_all_active = true;
                self.notify_panes(pane_mask, cx);
                return;
            }
            if mods.control && key == "u" {
                self.select_all_active = false;
                let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                let was_search_empty = self.search_query.is_empty();
                if let Some(s) = self.active_input_mut() {
                    s.clear();
                }
                if was_filter {
                    self.mark_library_filter_changed();
                }
                let extra = if !was_filter && !was_search_empty && self.active_route == NavRoute::Search {
                    DirtyPanes::MAIN
                } else {
                    0
                };
                self.notify_panes(pane_mask | extra, cx);
                return;
            }
            if mods.control && (key == "c" || key == "x") {
                let text = match self.focused_input {
                    FocusedInput::CatalogSearch => self.search_query.clone(),
                    FocusedInput::LibraryFilter => self.library_filter.clone(),
                    FocusedInput::None => String::new(),
                };
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                let mut extra = 0u8;
                if key == "x" {
                    self.select_all_active = false;
                    let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                    let was_search_empty = self.search_query.is_empty();
                    if let Some(s) = self.active_input_mut() {
                        s.clear();
                    }
                    if was_filter {
                        self.mark_library_filter_changed();
                    } else if !was_search_empty && self.active_route == NavRoute::Search {
                        extra |= DirtyPanes::MAIN;
                    }
                }
                self.notify_panes(pane_mask | extra, cx);
                return;
            }
            if mods.control && key == "v" {
                if let Some(clip) = cx.read_from_clipboard()
                    && let Some(text) = clip.text()
                {
                    let clean: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                    let replace = std::mem::take(&mut self.select_all_active);
                    let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                    let was_search_empty = self.search_query.is_empty();
                    if let Some(s) = self.active_input_mut() {
                        if replace {
                            s.clear();
                        }
                        s.push_str(&clean);
                    }
                    if was_filter {
                        self.mark_library_filter_changed();
                    }
                    let extra = if !was_filter
                        && was_search_empty != self.search_query.is_empty()
                        && self.active_route == NavRoute::Search
                    {
                        DirtyPanes::MAIN
                    } else {
                        0
                    };
                    self.notify_panes(pane_mask | extra, cx);
                }
                return;
            }

            if key == "backspace" {
                let replace = std::mem::take(&mut self.select_all_active);
                let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                let was_search_empty = self.search_query.is_empty();
                if replace {
                    if let Some(s) = self.active_input_mut() {
                        s.clear();
                    }
                    if was_filter {
                        self.mark_library_filter_changed();
                    }
                } else if mods.control {
                    self.delete_last_word_in_focused();
                } else {
                    if let Some(s) = self.active_input_mut() {
                        s.pop();
                    }
                    if was_filter {
                        self.mark_library_filter_changed();
                    }
                }
                let extra = if !was_filter
                    && was_search_empty != self.search_query.is_empty()
                    && self.active_route == NavRoute::Search
                {
                    DirtyPanes::MAIN
                } else {
                    0
                };
                self.notify_panes(pane_mask | extra, cx);
                return;
            }

            if key == "enter" {
                self.select_all_active = false;
                if self.focused_input == FocusedInput::CatalogSearch {
                    self.trigger_catalog_search(cx);
                } else {
                    self.focused_input = FocusedInput::None;
                    self.notify_panes(DirtyPanes::MAIN, cx);
                }
                return;
            }

            let text_to_insert: Option<&str> = if !mods.control && !mods.alt && !mods.platform {
                if let Some(ch) = &event.keystroke.key_char
                    && !ch.chars().any(char::is_control)
                {
                    Some(ch.as_str())
                } else if key == "space" {
                    Some(" ")
                } else {
                    None
                }
            } else {
                None
            };

            if let Some(ch) = text_to_insert {
                let replace = std::mem::take(&mut self.select_all_active);
                let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                let was_search_empty = self.search_query.is_empty();
                if let Some(s) = self.active_input_mut() {
                    if replace {
                        s.clear();
                    }
                    s.push_str(ch);
                }
                if was_filter {
                    self.mark_library_filter_changed();
                }
                let extra = if !was_filter
                    && was_search_empty != self.search_query.is_empty()
                    && self.active_route == NavRoute::Search
                {
                    DirtyPanes::MAIN
                } else {
                    0
                };
                self.notify_panes(pane_mask | extra, cx);
            }
            return;
        }

        if key == "/" && !mods.control && !mods.alt && !mods.platform {
            self.focused_input = FocusedInput::CatalogSearch;
            self.select_all_active = false;
            self.notify_panes(DirtyPanes::SIDEBAR, cx);
        } else if key == "space" && !mods.control && !mods.alt && !mods.platform {
            let _ = self.cmd_tx.send(BackendCommand::TogglePlayPause);
        } else if mods.control && key == "right" {
            let _ = self.cmd_tx.send(BackendCommand::Next);
        } else if mods.control && key == "left" {
            let _ = self.cmd_tx.send(BackendCommand::Previous);
        } else if mods.shift && key == "right" {
            let target = self.current_playback_secs() + 10.0;
            self.seek_to_optimistic(target);
            self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
        } else if mods.shift && key == "left" {
            let target = self.current_playback_secs() - 10.0;
            self.seek_to_optimistic(target);
            self.notify_panes(DirtyPanes::PLAYER_BAR, cx);
        } else if mods.control && key == "up" {
            self.set_volume(self.playback.volume + 0.05, cx);
        } else if mods.control && key == "down" {
            self.set_volume(self.playback.volume - 0.05, cx);
        } else if !mods.control && !mods.alt && !mods.platform {
            match key {
                "m" => self.toggle_mute(cx),
                "l" => self.toggle_right_panel(RightPanelMode::Lyrics, cx),
                "q" => self.toggle_right_panel(RightPanelMode::Queue, cx),
                "s" => {
                    let _ = self.cmd_tx.send(BackendCommand::ToggleShuffle);
                }
                "r" => {
                    let _ = self.cmd_tx.send(BackendCommand::CycleRepeat);
                }
                _ => {}
            }
        }
    }
}

impl Render for AppleMusicApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let next_scale = window.scale_factor();
        if (next_scale - self.scale_factor).abs() > 0.05 {
            self.scale_factor = next_scale;
        }

        if self.title_dirty {
            self.title_dirty = false;
            let next_title = match &self.playback.now_playing {
                Some(t) => format!("{} — {} · Apple Music", t.title, t.artist),
                None => "Apple Music".to_string(),
            };
            if next_title != self.last_window_title {
                window.set_window_title(&next_title);
                self.last_window_title = next_title;
            }
        }

        let sidebar_style = div().w(px(236.)).h_full().flex_none().style().clone();
        let main_style = div().flex_1().min_w_0().h_full().style().clone();
        let player_style = div().w_full().h(px(84.)).flex_none().style().clone();

        let mut middle = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .child(self.sidebar_view.clone().cached(sidebar_style))
            .child(self.main_area_view.clone().cached(main_style));

        if self.right_panel.is_some() {
            let panel_style = div().w(px(320.)).h_full().flex_none().style().clone();
            middle = middle.child(self.right_panel_view.clone().cached(panel_style));
        }

        div()
            .size_full()
            .image_cache(self.image_cache.clone())
            .bg(c(BG_WINDOW))
            .text_color(c(TEXT_PRIMARY))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev, _window, cx| {
                    this.finish_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _ev, _window, cx| {
                    this.go_back(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _ev, _window, cx| {
                    this.go_forward(cx);
                }),
            )
            .flex()
            .flex_col()
            .child(middle)
            .child(self.player_bar_view.clone().cached(player_style))
    }
}

fn route_to_pref_str(route: &NavRoute) -> Option<&'static str> {
    match route {
        NavRoute::Home => Some("home"),
        NavRoute::NewReleases => Some("new_releases"),
        NavRoute::Charts => Some("charts"),
        NavRoute::Search => Some("search"),
        NavRoute::LibrarySongs => Some("library_songs"),
        NavRoute::LibraryAlbums => Some("library_albums"),
        NavRoute::LibraryArtists => Some("library_artists"),
        NavRoute::Detail(_) => None,
    }
}

fn pref_str_to_route(s: &str) -> Option<NavRoute> {
    match s {
        "home" => Some(NavRoute::Home),
        "new_releases" => Some(NavRoute::NewReleases),
        "charts" => Some(NavRoute::Charts),
        "search" => Some(NavRoute::Search),
        "library_songs" => Some(NavRoute::LibrarySongs),
        "library_albums" => Some(NavRoute::LibraryAlbums),
        "library_artists" => Some(NavRoute::LibraryArtists),
        _ => None,
    }
}

pub fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle_lower.as_bytes();
        if nb.len() > hb.len() {
            return false;
        }
        let first = nb[0];
        for i in 0..=hb.len() - nb.len() {
            if hb[i].to_ascii_lowercase() == first {
                let mut matched = true;
                for j in 1..nb.len() {
                    if hb[i + j].to_ascii_lowercase() != nb[j] {
                        matched = false;
                        break;
                    }
                }
                if matched {
                    return true;
                }
            }
        }
        false
    } else {
        haystack.to_lowercase().contains(needle_lower)
    }
}

pub fn cmp_icase(a: &str, b: &str) -> Ordering {
    if a.is_ascii() && b.is_ascii() {
        for (&ba, &bb) in a.as_bytes().iter().zip(b.as_bytes().iter()) {
            let ord = ba.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
        }
        a.len().cmp(&b.len())
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

pub fn filter_and_sort_song_indices(
    songs: &[Track],
    q_lower: &str,
    sort_field: SongSortField,
    ascending: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = if q_lower.is_empty() {
        (0..songs.len()).collect()
    } else {
        (0..songs.len())
            .filter(|&i| {
                let s = &songs[i];
                contains_icase(&s.title, q_lower)
                    || contains_icase(&s.artist, q_lower)
                    || contains_icase(&s.album, q_lower)
            })
            .collect()
    };

    if sort_field != SongSortField::Default {
        indices.sort_by(|&a, &b| {
            let ta = &songs[a];
            let tb = &songs[b];
            let ord = match sort_field {
                SongSortField::Default => Ordering::Equal,
                SongSortField::Title => cmp_icase(&ta.title, &tb.title),
                SongSortField::Artist => cmp_icase(&ta.artist, &tb.artist)
                    .then_with(|| cmp_icase(&ta.title, &tb.title)),
                SongSortField::Album => cmp_icase(&ta.album, &tb.album)
                    .then_with(|| ta.track_number.cmp(&tb.track_number)),
                SongSortField::Duration => ta.duration_ms.cmp(&tb.duration_ms),
            };
            if ascending { ord } else { ord.reverse() }
        });
    }
    indices
}

pub fn filter_and_sort_album_indices(
    albums: &[Album],
    q_lower: &str,
    sort_field: AlbumSortField,
    ascending: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = if q_lower.is_empty() {
        (0..albums.len()).collect()
    } else {
        (0..albums.len())
            .filter(|&i| {
                let a = &albums[i];
                contains_icase(&a.name, q_lower) || contains_icase(&a.artist, q_lower)
            })
            .collect()
    };

    if sort_field != AlbumSortField::Default {
        indices.sort_by(|&a, &b| {
            let aa = &albums[a];
            let ab = &albums[b];
            let ord = match sort_field {
                AlbumSortField::Default => Ordering::Equal,
                AlbumSortField::Title => cmp_icase(&aa.name, &ab.name),
                AlbumSortField::Artist => cmp_icase(&aa.artist, &ab.artist)
                    .then_with(|| cmp_icase(&aa.name, &ab.name)),
                AlbumSortField::Year => {
                    let ya = aa
                        .release_date
                        .as_deref()
                        .or(aa.release_year.as_deref())
                        .unwrap_or("");
                    let yb = ab
                        .release_date
                        .as_deref()
                        .or(ab.release_year.as_deref())
                        .unwrap_or("");
                    ya.cmp(yb)
                }
            };
            if ascending { ord } else { ord.reverse() }
        });
    }
    indices
}

pub fn filter_artist_indices(artists: &[Artist], q_lower: &str) -> Vec<usize> {
    if q_lower.is_empty() {
        (0..artists.len()).collect()
    } else {
        (0..artists.len())
            .filter(|&i| contains_icase(&artists[i].name, q_lower))
            .collect()
    }
}

pub fn slider_fraction(mouse_x: Pixels, bounds: Bounds<Pixels>) -> Option<f64> {
    let width = f32::from(bounds.size.width);
    if width <= 1.0 {
        return None;
    }
    let frac = ((f32::from(mouse_x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0);
    Some(frac as f64)
}

const MAX_HISTORY_LEN: usize = 32;

fn push_capped(stack: &mut Vec<NavRoute>, route: NavRoute) {
    stack.push(route);
    if stack.len() > MAX_HISTORY_LEN {
        stack.remove(0);
    }
}

fn history_navigate(
    active: &mut NavRoute,
    back: &mut Vec<NavRoute>,
    forward: &mut Vec<NavRoute>,
    next: NavRoute,
) -> bool {
    if *active == next {
        return false;
    }
    let prev = std::mem::replace(active, next);
    push_capped(back, prev);
    forward.clear();
    true
}

fn history_back(
    active: &mut NavRoute,
    back: &mut Vec<NavRoute>,
    forward: &mut Vec<NavRoute>,
) -> bool {
    let Some(prev) = back.pop() else {
        return false;
    };
    let cur = std::mem::replace(active, prev);
    push_capped(forward, cur);
    true
}

fn history_forward(
    active: &mut NavRoute,
    back: &mut Vec<NavRoute>,
    forward: &mut Vec<NavRoute>,
) -> bool {
    let Some(next) = forward.pop() else {
        return false;
    };
    let cur = std::mem::replace(active, next);
    push_capped(back, cur);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_navigation_history_back_forward_and_clear() {
        let mut active = NavRoute::Home;
        let mut back = Vec::new();
        let mut forward = Vec::new();

        assert!(!history_back(&mut active, &mut back, &mut forward));
        assert!(!history_forward(&mut active, &mut back, &mut forward));

        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::Charts));
        assert!(history_navigate(
            &mut active,
            &mut back,
            &mut forward,
            NavRoute::LibrarySongs
        ));
        assert_eq!(active, NavRoute::LibrarySongs);
        assert_eq!(back, vec![NavRoute::Home, NavRoute::Charts]);
        assert!(forward.is_empty());

        assert!(!history_navigate(
            &mut active,
            &mut back,
            &mut forward,
            NavRoute::LibrarySongs
        ));

        assert!(history_back(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::Charts);
        assert_eq!(back, vec![NavRoute::Home]);
        assert_eq!(forward, vec![NavRoute::LibrarySongs]);

        assert!(history_forward(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::LibrarySongs);
        assert_eq!(back, vec![NavRoute::Home, NavRoute::Charts]);
        assert!(forward.is_empty());

        assert!(history_back(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::Charts);
        assert!(!forward.is_empty());
        assert!(history_navigate(
            &mut active,
            &mut back,
            &mut forward,
            NavRoute::LibraryAlbums
        ));
        assert!(forward.is_empty());
        assert_eq!(active, NavRoute::LibraryAlbums);
    }

    #[test]
    fn test_navigation_history_capped() {
        let mut active = NavRoute::Home;
        let mut back = Vec::new();
        let mut forward = Vec::new();

        for i in 0..45 {
            let next = NavRoute::Detail(DetailKey::Album {
                id: i.to_string(),
                is_library: false,
                title: format!("Album {i}"),
            });
            assert!(history_navigate(&mut active, &mut back, &mut forward, next));
        }
        assert_eq!(back.len(), MAX_HISTORY_LEN);
    }

    #[test]
    fn test_slider_fraction() {
        use gpui::{point, px, size};
        let empty = Bounds::new(point(px(10.), px(0.)), size(px(0.), px(10.)));
        assert!(slider_fraction(px(15.), empty).is_none());

        let bounds = Bounds::new(point(px(100.), px(0.)), size(px(200.), px(18.)));
        assert_eq!(slider_fraction(px(50.), bounds), Some(0.0));
        assert_eq!(slider_fraction(px(100.), bounds), Some(0.0));
        assert!((slider_fraction(px(200.), bounds).unwrap() - 0.5).abs() < 1e-6);
        assert_eq!(slider_fraction(px(300.), bounds), Some(1.0));
        assert_eq!(slider_fraction(px(450.), bounds), Some(1.0));
    }

    #[test]
    fn test_contains_icase_and_cmp_icase() {
        assert!(contains_icase("Daft Punk", ""));
        assert!(contains_icase("Discovery (Deluxe)", "deluxe"));
        assert!(contains_icase("Around the World", "world"));
        assert!(!contains_icase("Short", "much longer needle"));
        assert!(contains_icase("Café Del Mar", "café"));
        assert!(!contains_icase("Daft Punk", "justice"));

        assert_eq!(cmp_icase("alpha", "Alpha"), Ordering::Equal);
        assert_eq!(cmp_icase("Alpha", "beta"), Ordering::Less);
        assert_eq!(cmp_icase("app", "apple"), Ordering::Less);
        assert!(cmp_icase("Élan", "beta").is_gt());
    }

    #[test]
    fn test_filter_and_sort_song_indices() {
        let songs = vec![
            Track {
                id: "1".into(),
                title: "Zebra".into(),
                artist: "Beta".into(),
                album: "gamma".into(),
                duration_ms: 200_000,
                ..Default::default()
            },
            Track {
                id: "2".into(),
                title: "Alpha".into(),
                artist: "alpha artist".into(),
                album: "Delta".into(),
                duration_ms: 100_000,
                ..Default::default()
            },
            Track {
                id: "3".into(),
                title: "Middle".into(),
                artist: "Charlie".into(),
                album: "Alpha Album".into(),
                duration_ms: 300_000,
                ..Default::default()
            },
        ];

        assert_eq!(
            filter_and_sort_song_indices(&songs, "", SongSortField::Default, true),
            vec![0, 1, 2]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, "alpha", SongSortField::Title, true),
            vec![1, 2]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, "", SongSortField::Title, true),
            vec![1, 2, 0]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, "", SongSortField::Title, false),
            vec![0, 2, 1]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, "", SongSortField::Artist, true),
            vec![1, 0, 2]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, "", SongSortField::Album, true),
            vec![2, 1, 0]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, "", SongSortField::Duration, false),
            vec![2, 0, 1]
        );
    }

    #[test]
    fn test_filter_and_sort_album_indices() {
        let albums = vec![
            Album {
                id: "1".into(),
                name: "Zulu".into(),
                artist: "Art B".into(),
                release_date: Some("2020-01-01".into()),
                ..Default::default()
            },
            Album {
                id: "2".into(),
                name: "Alpha".into(),
                artist: "Art A".into(),
                release_date: Some("2026-05-01".into()),
                ..Default::default()
            },
        ];

        assert_eq!(
            filter_and_sort_album_indices(&albums, "", AlbumSortField::Default, true),
            vec![0, 1]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, "", AlbumSortField::Title, true),
            vec![1, 0]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, "", AlbumSortField::Artist, false),
            vec![0, 1]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, "", AlbumSortField::Year, false),
            vec![1, 0]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, "zulu", AlbumSortField::Title, true),
            vec![0]
        );
    }

    #[test]
    fn test_filter_artist_indices() {
        let artists = vec![
            Artist {
                id: "1".into(),
                name: "Daft Punk".into(),
                ..Default::default()
            },
            Artist {
                id: "2".into(),
                name: "Justice".into(),
                ..Default::default()
            },
            Artist {
                id: "3".into(),
                name: "deadmau5".into(),
                ..Default::default()
            },
        ];
        assert_eq!(filter_artist_indices(&artists, ""), vec![0, 1, 2]);
        assert_eq!(filter_artist_indices(&artists, "daft"), vec![0]);
        assert_eq!(filter_artist_indices(&artists, "st"), vec![1]);
    }
}
