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
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseMoveEvent, NavigationDirection, ParentElement,
    Pixels, Render, ScrollHandle, ScrollStrategy, SharedString, Styled, Task,
    UniformListScrollHandle, Window, div, px,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::backend::BackendHandle;
use crate::model::{
    Album, Artist, BackendCommand, BackendEvent, ChartsFeed, ContainerKind, DetailContent,
    EngineStatus, HomeFeed, NewReleasesFeed, PlaybackSnapshot, Playlist, SearchResults, Track,
    TrackLyrics, artwork_cache_key_u64, compare_albums_by_release_desc, compute_queue_selection,
};
use crate::ui::image_cache::LruImageCache;
use crate::ui::player_bar::render_player_bar;
use crate::ui::right_panel::render_right_panel;
use crate::ui::sidebar::render_sidebar;
use crate::ui::theme::{BG_WINDOW, TEXT_PRIMARY, c};
use crate::ui::views::render_main_area;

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
    pub new_releases: Arc<NewReleasesFeed>,
    pub charts: Arc<ChartsFeed>,
    pub guest_recent_albums: Arc<[Album]>,
    pub search_results: Option<Arc<SearchResults>>,
    pub search_error: Option<String>,
    pub search_loading: bool,
    pub recent_searches: Vec<String>,

    pub library_songs: Vec<Track>,
    pub library_albums: Vec<Album>,
    pub library_artists: Vec<Artist>,
    pub library_playlists: Vec<Playlist>,
    song_haystacks: Vec<String>,
    album_haystacks: Vec<String>,
    artist_haystacks: Vec<String>,
    pub library_catalog_song_ids: HashSet<String>,
    pub library_catalog_album_ids: HashSet<String>,
    pub filtered_song_indices: Vec<usize>,
    pub filtered_album_indices: Vec<usize>,
    pub filtered_artist_indices: Vec<usize>,
    pub song_sort: (SongSortField, bool),
    pub album_sort: (AlbumSortField, bool),

    pub details_cache: HashMap<String, Arc<DetailContent>>,
    pub lyrics_by_track: HashMap<String, Arc<TrackLyrics>>,
    pub artwork_paths: HashMap<(u64, u32), Arc<Path>>,
    artwork_requested: RefCell<HashMap<(u64, u32), Option<Instant>>>,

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
    pub last_lyric_scroll: Option<(String, Option<usize>)>,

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

    _tasks: Vec<Task<()>>,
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
                    for ev in batch {
                        app.handle_backend_event(ev, cx);
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        });

        let tick_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let res = this.update(cx, |app, cx| {
                    let mut should_notify = false;
                    if app.playback.state.is_playing()
                        && app.last_time_sync.elapsed() >= Duration::from_millis(220)
                    {
                        should_notify = true;
                    }
                    if let Some((_, is_err, set_at)) = &app.notification {
                        let ttl = if *is_err {
                            Duration::from_secs(7)
                        } else {
                            Duration::from_secs(4)
                        };
                        if set_at.elapsed() >= ttl {
                            app.notification = None;
                            should_notify = true;
                        }
                    }
                    if should_notify {
                        cx.notify();
                    }
                });
                if res.is_err() {
                    break;
                }
            }
        });

        Self {
            focus_handle,
            image_cache,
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
            new_releases: Arc::new(NewReleasesFeed::default()),
            charts: Arc::new(ChartsFeed::default()),
            guest_recent_albums: Arc::from([]),
            search_results: None,
            search_error: None,
            search_loading: false,
            recent_searches: Vec::new(),
            library_songs: Vec::new(),
            library_albums: Vec::new(),
            library_artists: Vec::new(),
            library_playlists: Vec::new(),
            song_haystacks: Vec::new(),
            album_haystacks: Vec::new(),
            artist_haystacks: Vec::new(),
            library_catalog_song_ids: HashSet::new(),
            library_catalog_album_ids: HashSet::new(),
            filtered_song_indices: Vec::new(),
            filtered_album_indices: Vec::new(),
            filtered_artist_indices: Vec::new(),
            song_sort: (SongSortField::Default, true),
            album_sort: (AlbumSortField::Default, true),
            details_cache: HashMap::new(),
            lyrics_by_track: HashMap::new(),
            artwork_paths: HashMap::new(),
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
            last_lyric_scroll: None,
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
            _tasks: vec![event_task, tick_task],
        }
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
        let route_key = route_to_pref_str(&self.active_route).unwrap_or("home").to_string();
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

    fn handle_backend_event(&mut self, ev: BackendEvent, cx: &mut Context<Self>) {
        match ev {
            BackendEvent::EngineStatus(status) => {
                self.engine_status = status;
                self.update_connected_label();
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
            }
            BackendEvent::PlaybackUpdated(mut snap) => {
                if self.active_drag == ActiveDrag::Volume {
                    snap.volume = self.playback.volume;
                } else if snap.volume > 0.01 {
                    self.saved_unmuted_volume = snap.volume;
                }
                self.playback = snap;
                self.last_time_sync = Instant::now();
            }
            BackendEvent::PlaybackTimeUpdated {
                current_time_secs,
                duration_secs,
            } => {
                if let Some(until) = self.seek_grace_until
                    && Instant::now() < until
                    && (current_time_secs - self.current_playback_secs()).abs() > 1.5
                {
                    return;
                }
                self.seek_grace_until = None;
                self.playback.current_time_secs = current_time_secs;
                if duration_secs > 0.0 {
                    self.playback.duration_secs = duration_secs;
                }
                self.last_time_sync = Instant::now();
            }
            BackendEvent::PlaybackVolumeUpdated(vol) => {
                if self.active_drag != ActiveDrag::Volume {
                    self.playback.volume = vol;
                    if vol > 0.01 {
                        self.saved_unmuted_volume = vol;
                    }
                }
            }
            BackendEvent::HomeLoaded(home) => {
                self.home = Arc::new(home);
            }
            BackendEvent::NewReleasesLoaded(feed) => {
                self.new_releases = Arc::new(feed);
            }
            BackendEvent::ChartsLoaded(charts) => {
                let mut sorted_albums = charts.albums.clone();
                sorted_albums.sort_by(compare_albums_by_release_desc);
                self.guest_recent_albums = Arc::from(sorted_albums);
                self.charts = Arc::new(charts);
            }
            BackendEvent::SearchCompleted(res) => {
                self.search_loading = false;
                self.search_error = None;
                self.search_results = Some(Arc::new(res));
            }
            BackendEvent::SearchFailed(err) => {
                self.search_loading = false;
                self.search_error = Some(err);
            }
            BackendEvent::LibrarySongsLoaded(songs) => {
                self.library_catalog_song_ids.clear();
                self.song_haystacks = songs
                    .iter()
                    .map(|s| {
                        if let Some(cat) = s.effective_catalog_id() {
                            self.library_catalog_song_ids.insert(cat.to_string());
                        }
                        format!(
                            "{}\n{}\n{}",
                            s.title.to_lowercase(),
                            s.artist.to_lowercase(),
                            s.album.to_lowercase()
                        )
                    })
                    .collect();
                self.library_songs = songs;
                self.recompute_library_filters();
            }
            BackendEvent::LibraryAlbumsLoaded(albums) => {
                self.library_catalog_album_ids.clear();
                self.album_haystacks = albums
                    .iter()
                    .map(|a| {
                        if let Some(cat) = &a.catalog_id {
                            self.library_catalog_album_ids.insert(cat.clone());
                        }
                        format!("{}\n{}", a.name.to_lowercase(), a.artist.to_lowercase())
                    })
                    .collect();
                self.library_albums = albums;
                self.recompute_library_filters();
            }
            BackendEvent::LibraryArtistsLoaded(artists) => {
                self.artist_haystacks = artists
                    .iter()
                    .map(|a| a.name.to_lowercase())
                    .collect();
                self.library_artists = artists;
                self.recompute_library_filters();
            }
            BackendEvent::LibraryPlaylistsLoaded(playlists) => {
                self.library_playlists = playlists;
            }
            BackendEvent::DetailLoaded { request_id, detail } => {
                self.details_cache.insert(request_id, Arc::new(detail));
            }
            BackendEvent::LyricsLoaded(lyrics) => {
                self.lyrics_by_track
                    .insert(lyrics.track_id.clone(), Arc::new(lyrics));
            }
            BackendEvent::ArtworkReady { cache_key, path } => {
                if let Some(pair) = parse_cache_key_pair(&cache_key) {
                    self.artwork_requested.borrow_mut().remove(&pair);
                    self.artwork_paths.insert(pair, Arc::from(path.as_path()));
                }
            }
            BackendEvent::ArtworkFailed { cache_key } => {
                if let Some(pair) = parse_cache_key_pair(&cache_key) {
                    self.artwork_requested
                        .borrow_mut()
                        .insert(pair, Some(Instant::now()));
                }
            }
            BackendEvent::Notification { message, is_error } => {
                self.notification = Some((message, is_error, Instant::now()));
            }
            BackendEvent::RaiseWindowRequested => {
                cx.activate(true);
            }
            BackendEvent::QuitRequested => {
                cx.quit();
            }
        }
    }

    pub fn set_notification(&mut self, msg: &str, is_error: bool, cx: &mut Context<Self>) {
        self.notification = Some((msg.to_string(), is_error, Instant::now()));
        cx.notify();
    }

    pub fn artwork_for(&self, url: Option<&str>, size: u32) -> Option<Arc<Path>> {
        let url = url?.trim();
        if url.is_empty() {
            return None;
        }
        let hash = artwork_cache_key_u64(url, size);
        let pair = (hash, size);
        if let Some(path) = self.artwork_paths.get(&pair) {
            return Some(Arc::clone(path));
        }

        let mut reqs = self.artwork_requested.borrow_mut();
        let should_request = match reqs.get(&pair) {
            None => true,
            Some(None) => false,
            Some(Some(failed_at)) => failed_at.elapsed() >= Duration::from_secs(30),
        };
        if should_request {
            reqs.insert(pair, None);
            let _ = self.cmd_tx.send(BackendCommand::RequestArtwork {
                url: url.to_string(),
                size,
            });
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
            self.focused_input = FocusedInput::None;
            self.select_all_active = false;
            cx.notify();
        } else if self.focused_input != FocusedInput::None {
            self.focused_input = FocusedInput::None;
            self.select_all_active = false;
            cx.notify();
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
            if !matches!(self.active_route, NavRoute::Detail(_)) {
                self.persist_ui_prefs();
            }
            cx.notify();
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
            if !matches!(self.active_route, NavRoute::Detail(_)) {
                self.persist_ui_prefs();
            }
            cx.notify();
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
            self.open_album(aid.clone(), is_lib, track.album.clone(), cx);
            return;
        }
        let target_album = track.album.trim();
        if !target_album.is_empty()
            && let Some(found) = self
                .library_albums
                .iter()
                .find(|a| {
                    a.name.eq_ignore_ascii_case(target_album)
                        && (track.artist.is_empty()
                            || a.artist.eq_ignore_ascii_case(track.artist.trim()))
                })
                .or_else(|| {
                    self.library_albums
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(target_album))
                })
                .cloned()
        {
            self.open_album(found.id, found.is_library, found.name, cx);
            return;
        }
        if !target_album.is_empty() {
            self.search_query = format!("{target_album} {}", track.artist).trim().to_string();
            self.trigger_catalog_search(cx);
        }
    }

    pub fn open_track_artist(&mut self, track: &Track, cx: &mut Context<Self>) {
        if let Some(aid) = &track.artist_id
            && !aid.is_empty()
        {
            let is_lib = aid.starts_with("r.");
            self.open_artist(aid.clone(), is_lib, track.artist.clone(), cx);
            return;
        }
        let target_artist = track.artist.trim();
        if !target_artist.is_empty()
            && let Some(found) = self
                .library_artists
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(target_artist))
                .cloned()
        {
            if let Some(cat_id) = found.catalog_id {
                self.open_artist(cat_id, false, found.name, cx);
            } else {
                self.open_artist(found.id, found.is_library, found.name, cx);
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
        if self.right_panel == Some(mode) {
            self.right_panel = None;
        } else {
            self.right_panel = Some(mode);
            if mode == RightPanelMode::Queue && !self.playback.queue.is_empty() {
                self.queue_scroll_handle
                    .scroll_to_item(self.playback.queue_position, ScrollStrategy::Center);
            }
            if mode == RightPanelMode::Lyrics {
                self.last_lyric_scroll = None;
            }
        }
        self.persist_ui_prefs();
        cx.notify();
    }

    pub fn set_volume(&mut self, vol: f64, cx: &mut Context<Self>) {
        let clamped = vol.clamp(0.0, 1.0);
        if clamped > 0.01 {
            self.saved_unmuted_volume = clamped;
        }
        self.playback.volume = clamped;
        self.last_sent_volume = clamped;
        let _ = self.cmd_tx.send(BackendCommand::SetVolume(clamped));
        cx.notify();
    }

    pub fn begin_volume_drag(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        self.active_drag = ActiveDrag::Volume;
        if let Some(vol) = slider_fraction(mouse_x, self.volume_bar_bounds.get()) {
            self.set_volume(vol, cx);
        }
    }

    pub fn begin_seek_drag(&mut self, mouse_x: Pixels, cx: &mut Context<Self>) {
        if self.playback.duration_secs <= 0.0 {
            return;
        }
        self.active_drag = ActiveDrag::Seek;
        if let Some(frac) = slider_fraction(mouse_x, self.seek_bar_bounds.get()) {
            self.seek_drag_secs = Some(frac * self.playback.duration_secs);
            cx.notify();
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
                    cx.notify();
                }
            }
            ActiveDrag::Seek => {
                if self.playback.duration_secs > 0.0
                    && let Some(frac) = slider_fraction(ev.position.x, self.seek_bar_bounds.get())
                {
                    self.seek_drag_secs = Some(frac * self.playback.duration_secs);
                    cx.notify();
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
                cx.notify();
            }
            ActiveDrag::Seek => {
                self.active_drag = ActiveDrag::None;
                if let Some(target) = self.seek_drag_secs.take() {
                    self.seek_to_optimistic(target);
                }
                cx.notify();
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
        self.recompute_library_filters();
        self.songs_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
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
        self.recompute_library_filters();
        self.albums_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub fn recompute_library_filters(&mut self) {
        let q = self.library_filter.trim().to_lowercase();
        let (song_field, song_asc) = self.song_sort;
        let (album_field, album_asc) = self.album_sort;

        self.filtered_song_indices = filter_and_sort_song_indices(
            &self.library_songs,
            &self.song_haystacks,
            &q,
            song_field,
            song_asc,
        );
        self.filtered_album_indices = filter_and_sort_album_indices(
            &self.library_albums,
            &self.album_haystacks,
            &q,
            album_field,
            album_asc,
        );
        self.filtered_artist_indices = filter_artist_indices(&self.artist_haystacks, &q);
        self.songs_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
        self.albums_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
        self.artists_scroll_handle
            .scroll_to_item(0, ScrollStrategy::Top);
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
                self.recompute_library_filters();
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
                self.focused_input = FocusedInput::None;
                self.select_all_active = false;
                cx.notify();
            } else if self.right_panel.is_some() {
                self.right_panel = None;
                self.persist_ui_prefs();
                cx.notify();
            } else if !self.nav_stack.is_empty() {
                self.go_back(cx);
            }
            return;
        }

        if mods.control && key == "k" {
            self.focused_input = FocusedInput::CatalogSearch;
            self.select_all_active = false;
            cx.notify();
            return;
        }

        if mods.control && key == "f" {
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
            cx.notify();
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
            if mods.control && key == "a" {
                self.select_all_active = true;
                cx.notify();
                return;
            }
            if mods.control && key == "u" {
                self.select_all_active = false;
                let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                if let Some(s) = self.active_input_mut() {
                    s.clear();
                }
                if was_filter {
                    self.recompute_library_filters();
                }
                cx.notify();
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
                if key == "x" {
                    self.select_all_active = false;
                    let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                    if let Some(s) = self.active_input_mut() {
                        s.clear();
                    }
                    if was_filter {
                        self.recompute_library_filters();
                    }
                }
                cx.notify();
                return;
            }
            if mods.control && key == "v" {
                if let Some(clip) = cx.read_from_clipboard()
                    && let Some(text) = clip.text()
                {
                    let clean: String = text.chars().filter(|c| *c != '\n' && *c != '\r').collect();
                    let replace = std::mem::take(&mut self.select_all_active);
                    let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                    if let Some(s) = self.active_input_mut() {
                        if replace {
                            s.clear();
                        }
                        s.push_str(&clean);
                    }
                    if was_filter {
                        self.recompute_library_filters();
                    }
                    cx.notify();
                }
                return;
            }

            if key == "backspace" {
                let replace = std::mem::take(&mut self.select_all_active);
                let was_filter = self.focused_input == FocusedInput::LibraryFilter;
                if replace {
                    if let Some(s) = self.active_input_mut() {
                        s.clear();
                    }
                    if was_filter {
                        self.recompute_library_filters();
                    }
                } else if mods.control {
                    self.delete_last_word_in_focused();
                } else {
                    if let Some(s) = self.active_input_mut() {
                        s.pop();
                    }
                    if was_filter {
                        self.recompute_library_filters();
                    }
                }
                cx.notify();
                return;
            }

            if key == "enter" {
                self.select_all_active = false;
                if self.focused_input == FocusedInput::CatalogSearch {
                    self.trigger_catalog_search(cx);
                } else {
                    self.focused_input = FocusedInput::None;
                    cx.notify();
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
                if let Some(s) = self.active_input_mut() {
                    if replace {
                        s.clear();
                    }
                    s.push_str(ch);
                }
                if was_filter {
                    self.recompute_library_filters();
                }
                cx.notify();
            }
            return;
        }

        // Global player & navigation shortcuts when no text field is active.
        if key == "/" && !mods.control && !mods.alt && !mods.platform {
            self.focused_input = FocusedInput::CatalogSearch;
            self.select_all_active = false;
            cx.notify();
        } else if key == "space" && !mods.control && !mods.alt && !mods.platform {
            let _ = self.cmd_tx.send(BackendCommand::TogglePlayPause);
        } else if mods.control && key == "right" {
            let _ = self.cmd_tx.send(BackendCommand::Next);
        } else if mods.control && key == "left" {
            let _ = self.cmd_tx.send(BackendCommand::Previous);
        } else if mods.shift && key == "right" {
            let target = self.current_playback_secs() + 10.0;
            self.seek_to_optimistic(target);
            cx.notify();
        } else if mods.shift && key == "left" {
            let target = self.current_playback_secs() - 10.0;
            self.seek_to_optimistic(target);
            cx.notify();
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
        let next_title = match &self.playback.now_playing {
            Some(t) => format!("{} — {} · Apple Music", t.title, t.artist),
            None => "Apple Music".to_string(),
        };
        if next_title != self.last_window_title {
            window.set_window_title(&next_title);
            self.last_window_title = next_title;
        }

        let viewport_w = window.viewport_size().width;
        let sidebar_w = px(236.);
        let panel_w = if self.right_panel.is_some() {
            px(320.)
        } else {
            px(0.)
        };
        let main_width = (viewport_w - sidebar_w - panel_w).max(px(260.));

        let mut middle = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .child(render_sidebar(self, cx))
            .child(render_main_area(self, main_width, cx));

        if let Some(mode) = self.right_panel {
            middle = middle.child(render_right_panel(self, mode, window, cx));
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
            .child(render_player_bar(self, cx))
    }
}

fn parse_cache_key_pair(cache_key: &str) -> Option<(u64, u32)> {
    let (hex, sz) = cache_key.split_once('_')?;
    let hash = u64::from_str_radix(hex, 16).ok()?;
    let size = sz.parse::<u32>().ok()?;
    Some((hash, size))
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

pub fn filter_and_sort_song_indices(
    songs: &[Track],
    haystacks: &[String],
    q_lower: &str,
    sort_field: SongSortField,
    ascending: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = if q_lower.is_empty() {
        (0..songs.len()).collect()
    } else {
        (0..songs.len())
            .filter(|&i| {
                haystacks.get(i).is_some_and(|h| h.contains(q_lower))
                    || (i >= haystacks.len()
                        && (songs[i].title.to_lowercase().contains(q_lower)
                            || songs[i].artist.to_lowercase().contains(q_lower)
                            || songs[i].album.to_lowercase().contains(q_lower)))
            })
            .collect()
    };

    if sort_field != SongSortField::Default {
        indices.sort_by(|&a, &b| {
            let ta = &songs[a];
            let tb = &songs[b];
            let ord = match sort_field {
                SongSortField::Default => Ordering::Equal,
                SongSortField::Title => cmp_ascii_or_lower(&ta.title, &tb.title),
                SongSortField::Artist => cmp_ascii_or_lower(&ta.artist, &tb.artist)
                    .then_with(|| cmp_ascii_or_lower(&ta.title, &tb.title)),
                SongSortField::Album => cmp_ascii_or_lower(&ta.album, &tb.album)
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
    haystacks: &[String],
    q_lower: &str,
    sort_field: AlbumSortField,
    ascending: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = if q_lower.is_empty() {
        (0..albums.len()).collect()
    } else {
        (0..albums.len())
            .filter(|&i| {
                haystacks.get(i).is_some_and(|h| h.contains(q_lower))
                    || (i >= haystacks.len()
                        && (albums[i].name.to_lowercase().contains(q_lower)
                            || albums[i].artist.to_lowercase().contains(q_lower)))
            })
            .collect()
    };

    if sort_field != AlbumSortField::Default {
        indices.sort_by(|&a, &b| {
            let aa = &albums[a];
            let ab = &albums[b];
            let ord = match sort_field {
                AlbumSortField::Default => Ordering::Equal,
                AlbumSortField::Title => cmp_ascii_or_lower(&aa.name, &ab.name),
                AlbumSortField::Artist => cmp_ascii_or_lower(&aa.artist, &ab.artist)
                    .then_with(|| cmp_ascii_or_lower(&aa.name, &ab.name)),
                AlbumSortField::Year => {
                    let ya = aa.release_date.as_deref().or(aa.release_year.as_deref()).unwrap_or("");
                    let yb = ab.release_date.as_deref().or(ab.release_year.as_deref()).unwrap_or("");
                    ya.cmp(yb)
                }
            };
            if ascending { ord } else { ord.reverse() }
        });
    }
    indices
}

pub fn filter_artist_indices(haystacks: &[String], q_lower: &str) -> Vec<usize> {
    if q_lower.is_empty() {
        (0..haystacks.len()).collect()
    } else {
        (0..haystacks.len())
            .filter(|&i| haystacks[i].contains(q_lower))
            .collect()
    }
}

fn cmp_ascii_or_lower(a: &str, b: &str) -> Ordering {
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

        // Empty stacks are no-ops.
        assert!(!history_back(&mut active, &mut back, &mut forward));
        assert!(!history_forward(&mut active, &mut back, &mut forward));

        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::Charts));
        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::LibrarySongs));
        assert_eq!(active, NavRoute::LibrarySongs);
        assert_eq!(back, vec![NavRoute::Home, NavRoute::Charts]);
        assert!(forward.is_empty());

        // Same-route navigation is ignored.
        assert!(!history_navigate(&mut active, &mut back, &mut forward, NavRoute::LibrarySongs));

        // Back moves to Charts and records LibrarySongs on forward stack.
        assert!(history_back(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::Charts);
        assert_eq!(back, vec![NavRoute::Home]);
        assert_eq!(forward, vec![NavRoute::LibrarySongs]);

        // Forward restores LibrarySongs.
        assert!(history_forward(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::LibrarySongs);
        assert_eq!(back, vec![NavRoute::Home, NavRoute::Charts]);
        assert!(forward.is_empty());

        // Navigating to a new route after Back clears Forward history.
        assert!(history_back(&mut active, &mut back, &mut forward));
        assert_eq!(active, NavRoute::Charts);
        assert!(!forward.is_empty());
        assert!(history_navigate(&mut active, &mut back, &mut forward, NavRoute::LibraryAlbums));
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
        let hays: Vec<String> = songs
            .iter()
            .map(|t| format!("{} {} {}", t.title, t.artist, t.album).to_lowercase())
            .collect();

        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "", SongSortField::Default, true),
            vec![0, 1, 2]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "alpha", SongSortField::Title, true),
            vec![1, 2]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "", SongSortField::Title, true),
            vec![1, 2, 0]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "", SongSortField::Title, false),
            vec![0, 2, 1]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "", SongSortField::Artist, true),
            vec![1, 0, 2]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "", SongSortField::Album, true),
            vec![2, 1, 0]
        );
        assert_eq!(
            filter_and_sort_song_indices(&songs, &hays, "", SongSortField::Duration, false),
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
        let hays: Vec<String> = albums
            .iter()
            .map(|a| format!("{} {}", a.name, a.artist).to_lowercase())
            .collect();

        assert_eq!(
            filter_and_sort_album_indices(&albums, &hays, "", AlbumSortField::Default, true),
            vec![0, 1]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, &hays, "", AlbumSortField::Title, true),
            vec![1, 0]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, &hays, "", AlbumSortField::Artist, false),
            vec![0, 1]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, &hays, "", AlbumSortField::Year, false),
            vec![1, 0]
        );
        assert_eq!(
            filter_and_sort_album_indices(&albums, &hays, "zulu", AlbumSortField::Title, true),
            vec![0]
        );
    }

    #[test]
    fn test_filter_artist_indices() {
        let hays = vec![
            "daft punk".to_string(),
            "justice".to_string(),
            "deadmau5".to_string(),
        ];
        assert_eq!(filter_artist_indices(&hays, ""), vec![0, 1, 2]);
        assert_eq!(filter_artist_indices(&hays, "daft"), vec![0]);
        assert_eq!(filter_artist_indices(&hays, "st"), vec![1]);
    }
}
