use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use gpui::SharedString;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Track {
    pub id: SharedString,
    pub catalog_id: Option<SharedString>,
    pub play_id: SharedString,
    pub title: SharedString,
    pub artist: SharedString,
    pub album: SharedString,
    pub album_id: Option<SharedString>,
    pub artist_id: Option<SharedString>,
    pub duration_ms: u64,
    pub artwork_url: Option<SharedString>,
    pub explicit: bool,
    pub track_number: u32,
    pub is_library: bool,
}

impl Track {
    pub fn duration_secs(&self) -> f64 {
        self.duration_ms as f64 / 1000.0
    }

    /// Best identifier for playback queueing via MusicKit.
    pub fn effective_play_id(&self) -> &str {
        if !self.play_id.is_empty() {
            &self.play_id
        } else if let Some(cat) = &self.catalog_id
            && !cat.is_empty()
        {
            cat
        } else {
            &self.id
        }
    }

    /// Best identifier for catalog operations such as lyrics or adding to library.
    pub fn effective_catalog_id(&self) -> Option<&str> {
        if let Some(cat) = &self.catalog_id
            && !cat.is_empty()
        {
            Some(cat.as_str())
        } else if !self.is_library && !self.id.is_empty() {
            Some(self.id.as_str())
        } else {
            None
        }
    }

    /// True if two tracks represent the same underlying recording across library/catalog views.
    pub fn matches_track(&self, other: &Track) -> bool {
        if self.effective_play_id() == other.effective_play_id() {
            return true;
        }
        if let (Some(a), Some(b)) = (self.effective_catalog_id(), other.effective_catalog_id())
            && !a.is_empty()
            && a == b
        {
            return true;
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Album {
    pub id: SharedString,
    pub catalog_id: Option<SharedString>,
    pub name: SharedString,
    pub artist: SharedString,
    pub artist_id: Option<SharedString>,
    pub artwork_url: Option<SharedString>,
    pub release_year: Option<SharedString>,
    pub release_date: Option<SharedString>,
    pub is_single: bool,
    pub track_count: u32,
    pub genre: Option<SharedString>,
    pub is_library: bool,
    pub editorial_notes: Option<SharedString>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Artist {
    pub id: SharedString,
    pub catalog_id: Option<SharedString>,
    pub name: SharedString,
    pub artwork_url: Option<SharedString>,
    pub is_library: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Playlist {
    pub id: SharedString,
    pub name: SharedString,
    pub curator: Option<SharedString>,
    pub description: Option<SharedString>,
    pub artwork_url: Option<SharedString>,
    pub is_library: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SearchResults {
    pub query: SharedString,
    pub songs: Arc<[Track]>,
    pub albums: Arc<[Album]>,
    pub artists: Arc<[Artist]>,
    pub playlists: Arc<[Playlist]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RecommendationGroup {
    pub id: SharedString,
    pub title: SharedString,
    pub albums: Arc<[Album]>,
    pub playlists: Arc<[Playlist]>,
    pub tracks: Arc<[Track]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HomeFeed {
    pub recently_played_albums: Arc<[Album]>,
    pub recently_played_playlists: Arc<[Playlist]>,
    pub recently_played_tracks: Arc<[Track]>,
    pub recommendations: Vec<RecommendationGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartsFeed {
    pub songs: Arc<[Track]>,
    pub albums: Arc<[Album]>,
    pub playlists: Arc<[Playlist]>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NewReleasesFeed {
    pub for_you: Arc<[Album]>,
    pub new_music_mix: Option<Playlist>,
    pub extra_shelves: Vec<RecommendationGroup>,
}

impl NewReleasesFeed {
    pub fn is_empty(&self) -> bool {
        self.for_you.is_empty()
            && self.new_music_mix.is_none()
            && self.extra_shelves.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DetailContent {
    Album {
        album: Album,
        tracks: Arc<[Track]>,
    },
    Playlist {
        playlist: Playlist,
        tracks: Arc<[Track]>,
    },
    Artist {
        artist: Artist,
        top_songs: Arc<[Track]>,
        albums: Arc<[Album]>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    #[default]
    None,
    Loading,
    Playing,
    Paused,
    Stopped,
    Ended,
    Seeking,
    Waiting,
    Stalled,
    Completed,
}

impl PlaybackState {
    #[allow(dead_code)]
    pub fn from_musickit_code(code: i64) -> Self {
        match code {
            0 => Self::None,
            1 => Self::Loading,
            2 => Self::Playing,
            3 => Self::Paused,
            4 => Self::Stopped,
            5 => Self::Ended,
            6 => Self::Seeking,
            8 => Self::Waiting,
            9 => Self::Stalled,
            10 => Self::Completed,
            _ => Self::None,
        }
    }

    pub fn is_playing(self) -> bool {
        matches!(self, Self::Playing)
    }

    pub fn is_buffering(self) -> bool {
        matches!(self, Self::Loading | Self::Waiting | Self::Seeking | Self::Stalled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ShuffleMode {
    #[default]
    Off,
    Songs,
}

impl ShuffleMode {
    #[allow(dead_code)]
    pub fn from_musickit_code(code: i64) -> Self {
        if code == 1 { Self::Songs } else { Self::Off }
    }

    pub fn is_on(self) -> bool {
        matches!(self, Self::Songs)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    None,
    One,
    All,
}

impl RepeatMode {
    #[allow(dead_code)]
    pub fn from_musickit_code(code: i64) -> Self {
        match code {
            1 => Self::One,
            2 => Self::All,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaybackSnapshot {
    pub state: PlaybackState,
    pub now_playing: Option<Track>,
    pub current_time_secs: f64,
    pub duration_secs: f64,
    pub volume: f64,
    pub shuffle: ShuffleMode,
    pub repeat: RepeatMode,
    pub queue: Arc<[Track]>,
    pub queue_position: usize,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            state: PlaybackState::None,
            now_playing: None,
            current_time_secs: 0.0,
            duration_secs: 0.0,
            volume: 0.75,
            shuffle: ShuffleMode::Off,
            repeat: RepeatMode::None,
            queue: Arc::from([]),
            queue_position: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    pub begin_secs: f64,
    pub end_secs: f64,
    pub text: SharedString,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct TrackLyrics {
    pub track_id: SharedString,
    pub lines: Vec<LyricLine>,
    pub is_synced: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct UserPreferences {
    pub volume: Option<f64>,
    pub unmuted_volume: Option<f64>,
    pub shuffle: Option<bool>,
    pub repeat: Option<RepeatMode>,
    pub storefront_id: Option<String>,
    pub was_authorized: bool,
    pub last_route: Option<String>,
    pub right_panel: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineStatus {
    Starting,
    Ready,
    SigningIn,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerKind {
    Album,
    Playlist,
}

impl ContainerKind {
    pub fn as_musickit_key(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Playlist => "playlist",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryItemKind {
    Songs,
    Albums,
    Playlists,
}

impl LibraryItemKind {
    pub fn as_api_key(self) -> &'static str {
        match self {
            Self::Songs => "songs",
            Self::Albums => "albums",
            Self::Playlists => "playlists",
        }
    }
}

#[derive(Debug, Clone)]
pub enum BackendCommand {
    TogglePlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    Seek(f64),
    SetVolume(f64),
    ToggleShuffle,
    SetShuffle(bool),
    CycleRepeat,
    SetRepeat(RepeatMode),
    PlayTracks {
        play_ids: Vec<String>,
        start_index: usize,
        shuffle: Option<bool>,
    },
    PlayContainer {
        kind: ContainerKind,
        id: String,
        shuffle: Option<bool>,
    },
    PlayQueueIndex(usize),
    PlayNext(String),
    PlayLater(String),
    RemoveFromQueue(usize),
    ClearQueue,
    Search(String),
    FetchCharts,
    FetchHome,
    FetchNewReleases {
        force: bool,
    },
    RefreshLibrary,
    FetchAlbumDetail {
        id: String,
        is_library: bool,
    },
    FetchPlaylistDetail {
        id: String,
        is_library: bool,
    },
    FetchArtistDetail {
        id: String,
        is_library: bool,
    },
    FetchLyrics {
        track_id: String,
        catalog_id: Option<String>,
        library_id: Option<String>,
    },
    AddToLibrary {
        kind: LibraryItemKind,
        id: String,
    },
    RequestArtwork {
        url: String,
        size: u32,
    },
    RestartEngine,
    SaveUiPrefs {
        last_route: String,
        right_panel: String,
    },
    StartSignIn,
    CancelSignIn,
    SignOut,
    RaiseWindow,
    QuitApp,
    Shutdown(Option<async_channel::Sender<()>>),
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    EngineStatus(EngineStatus),
    AuthChanged {
        is_authorized: bool,
        storefront_id: String,
        preview_only: bool,
    },
    PreferencesLoaded(UserPreferences),
    PlaybackUpdated(PlaybackSnapshot),
    PlaybackTimeUpdated {
        current_time_secs: f64,
        duration_secs: f64,
    },
    PlaybackVolumeUpdated(f64),
    HomeLoaded(Arc<HomeFeed>),
    NewReleasesLoaded(Arc<NewReleasesFeed>),
    ChartsLoaded(Arc<ChartsFeed>),
    SearchCompleted(Arc<SearchResults>),
    SearchFailed(String),
    LibrarySongsLoaded(Arc<[Track]>),
    LibraryAlbumsLoaded(Arc<[Album]>),
    LibraryArtistsLoaded(Arc<[Artist]>),
    LibraryPlaylistsLoaded(Arc<[Playlist]>),
    DetailLoaded {
        request_id: String,
        detail: Arc<DetailContent>,
    },
    LyricsLoaded(Arc<TrackLyrics>),
    ArtworkReady {
        hash: u64,
        size: u32,
        path: Arc<Path>,
    },
    ArtworkFailed {
        hash: u64,
        size: u32,
    },
    Notification {
        message: String,
        is_error: bool,
    },
    RaiseWindowRequested,
    QuitRequested,
}

struct StackFmt<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackFmt<N> {
    #[inline]
    fn new() -> Self {
        Self { buf: [0; N], len: 0 }
    }

    #[inline]
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl<const N: usize> std::fmt::Write for StackFmt<N> {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let avail = N.saturating_sub(self.len);
        let bytes = s.as_bytes();
        if bytes.len() > avail {
            return Err(std::fmt::Error);
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

/// Format seconds into `m:ss` or `h:mm:ss` without heap allocation.
pub fn format_duration_shared(secs: f64) -> SharedString {
    if !secs.is_finite() || secs <= 0.0 {
        return SharedString::new_static("0:00");
    }
    let total = secs.floor() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    let mut fmt = StackFmt::<24>::new();
    if hours > 0 {
        let _ = write!(fmt, "{hours}:{minutes:02}:{seconds:02}");
    } else {
        let _ = write!(fmt, "{minutes}:{seconds:02}");
    }
    SharedString::from(fmt.as_str())
}

/// Format a positive row index without heap allocation.
#[inline]
pub fn format_row_index_shared(num: u32) -> SharedString {
    let mut fmt = StackFmt::<16>::new();
    let _ = write!(fmt, "{num}");
    SharedString::from(fmt.as_str())
}

/// Format an ISO release date string (e.g. `2026-12-11`) into a human-friendly date without `Vec` allocation.
pub fn format_release_date(raw: &str) -> SharedString {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return SharedString::default();
    }
    let date_part = trimmed.split('T').next().unwrap_or("").trim();
    let mut parts = date_part.split('-');
    if let (Some(year), Some(month_str), day_opt, None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
        && year.len() == 4
    {
        match day_opt {
            Some(day_str) => {
                if let (Ok(month), Ok(day)) = (month_str.parse::<usize>(), day_str.parse::<u32>())
                    && (1..=12).contains(&month)
                    && (1..=31).contains(&day)
                {
                    let mut fmt = StackFmt::<24>::new();
                    if write!(fmt, "{} {}, {}", MONTHS[month - 1], day, year).is_ok() {
                        return SharedString::from(fmt.as_str());
                    }
                }
            }
            None => {
                if let Ok(month) = month_str.parse::<usize>()
                    && (1..=12).contains(&month)
                {
                    let mut fmt = StackFmt::<16>::new();
                    if write!(fmt, "{} {}", MONTHS[month - 1], year).is_ok() {
                        return SharedString::from(fmt.as_str());
                    }
                }
            }
        }
    }
    SharedString::from(trimmed)
}

/// Resolve Apple Music artwork URL templates (`{w}`, `{h}`, `{f}`, `{c}`) into a concrete URL.
pub fn artwork_url_for_size(template: &str, size: u32) -> String {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let size_str = size.to_string();
    let mut url = trimmed
        .replace("{w}", &size_str)
        .replace("{h}", &size_str)
        .replace("{f}", "jpg")
        .replace("{c}", "bb");

    if url.starts_with("//") {
        url = format!("https:{url}");
    }
    url
}

/// Normalize artwork cache size buckets: fixed non-templated URLs collapse to bucket `0`.
#[inline]
pub fn effective_artwork_bucket(template: &str, size: u32) -> u32 {
    if template.contains("{w}") || template.contains("{h}") {
        size
    } else {
        0
    }
}

/// Zero-allocation deterministic FNV-1a 64-bit hash matching `artwork_url_for_size`.
pub fn artwork_cache_key_u64(template: &str, size: u32) -> u64 {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return fnv1a_step(0xcbf29ce484222325, &[]);
    }
    let bucket = effective_artwork_bucket(trimmed, size);

    // Format `bucket` into a stack buffer (max 10 digits for u32).
    let mut size_buf = [0u8; 16];
    let mut n = bucket;
    let mut pos = size_buf.len();
    if n == 0 {
        pos -= 1;
        size_buf[pos] = b'0';
    } else {
        while n > 0 {
            pos -= 1;
            size_buf[pos] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    let size_bytes = &size_buf[pos..];

    let mut hash: u64 = 0xcbf29ce484222325;
    if trimmed.starts_with("//") {
        hash = fnv1a_step(hash, b"https:");
    }

    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &bytes[i..];
        if rest.starts_with(b"{w}") || rest.starts_with(b"{h}") {
            hash = fnv1a_step(hash, size_bytes);
            i += 3;
        } else if rest.starts_with(b"{f}") {
            hash = fnv1a_step(hash, b"jpg");
            i += 3;
        } else if rest.starts_with(b"{c}") {
            hash = fnv1a_step(hash, b"bb");
            i += 3;
        } else {
            hash = fnv1a_step(hash, &[bytes[i]]);
            i += 1;
        }
    }
    hash
}

#[cfg(test)]
/// Deterministic cache key for an artwork template + size pair.
pub fn artwork_cache_key(template: &str, size: u32) -> String {
    let bucket = effective_artwork_bucket(template, size);
    let hash = artwork_cache_key_u64(template, bucket);
    format!("{hash:016x}_{bucket}")
}

#[inline]
fn fnv1a_step(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Parse Apple Music TTML lyrics into `(lines, is_synced)`.
pub fn parse_ttml_lyrics(ttml: &str) -> (Vec<LyricLine>, bool) {
    let explicit_none = has_itunes_timing_none(ttml);
    let mut lines = Vec::new();
    let mut any_timed = false;
    let mut rest = ttml;

    while let Some(p_start) = rest.find("<p") {
        let after_p = &rest[p_start + 2..];
        // Ensure `<p` is `<p>`, `<p ...>`, or `<p/>` and not `<param>` etc.
        if let Some(first) = after_p.chars().next()
            && !first.is_whitespace()
            && first != '>'
            && first != '/'
        {
            rest = after_p;
            continue;
        }

        let Some(tag_end) = after_p.find('>') else {
            break;
        };
        let attrs = &after_p[..tag_end];
        let body_and_rest = &after_p[tag_end + 1..];

        // Skip self-closing `<p .../>`.
        if attrs.trim_end().ends_with('/') {
            rest = body_and_rest;
            continue;
        }

        let Some(close_idx) = body_and_rest.find("</p>") else {
            break;
        };
        let raw_body = &body_and_rest[..close_idx];
        rest = &body_and_rest[close_idx + 4..];

        let main_body = strip_role_spans(raw_body);
        let p_begin = extract_attr(attrs, "begin").and_then(parse_ttml_timestamp);
        let p_end = extract_attr(attrs, "end").and_then(parse_ttml_timestamp);
        let (span_begin, span_end) = extract_span_timing_bounds(&main_body);

        let effective_begin = p_begin.or(span_begin);
        let effective_end = p_end.or(span_end);
        if effective_begin.is_some() {
            any_timed = true;
        }

        let begin_secs = effective_begin.unwrap_or(0.0);
        let end_secs = effective_end.unwrap_or_else(|| {
            if effective_begin.is_some() {
                begin_secs + 4.0
            } else {
                0.0
            }
        });

        let cleaned = decode_xml_entities(&strip_xml_tags(&main_body));
        let normalized = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");

        if !normalized.is_empty() {
            lines.push(LyricLine {
                begin_secs,
                end_secs: end_secs.max(begin_secs),
                text: SharedString::from(normalized),
            });
        }
    }

    let is_synced = !explicit_none && any_timed && !lines.is_empty();
    (lines, is_synced)
}

fn has_itunes_timing_none(ttml: &str) -> bool {
    let head = ttml.split("<body").next().unwrap_or(ttml);
    extract_attr(head, "itunes:timing")
        .or_else(|| extract_attr(head, "timing"))
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("none"))
}

fn extract_span_timing_bounds(body: &str) -> (Option<f64>, Option<f64>) {
    let mut first_begin: Option<f64> = None;
    let mut last_end: Option<f64> = None;
    let mut rest = body;
    while let Some(idx) = rest.find("<span") {
        let after = &rest[idx + 5..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let attrs = &after[..tag_end];
        rest = &after[tag_end + 1..];
        if first_begin.is_none() {
            first_begin = extract_attr(attrs, "begin").and_then(parse_ttml_timestamp);
        }
        if let Some(end_ts) = extract_attr(attrs, "end").and_then(parse_ttml_timestamp) {
            last_end = Some(end_ts);
        }
    }
    (first_begin, last_end)
}

fn strip_role_spans(body: &str) -> String {
    if !body.contains("ttm:role") {
        return body.to_string();
    }
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(idx) = rest.find("<span") {
        out.push_str(&rest[..idx]);
        let after = &rest[idx + 5..];
        if let Some(first) = after.chars().next()
            && !first.is_whitespace()
            && first != '>'
            && first != '/'
        {
            out.push_str("<span");
            rest = after;
            continue;
        }
        let Some(tag_end) = after.find('>') else {
            out.push_str(&rest[idx..]);
            rest = "";
            break;
        };
        let attrs = &after[..tag_end];
        let role = extract_attr(attrs, "ttm:role");
        let is_hidden_role = role.is_some_and(|r| {
            r.eq_ignore_ascii_case("x-translation") || r.eq_ignore_ascii_case("x-roman")
        });
        if !is_hidden_role {
            out.push_str(&rest[idx..idx + 5 + tag_end + 1]);
            rest = &after[tag_end + 1..];
            continue;
        }

        // Self-closing span with translation/roman role
        if attrs.trim_end().ends_with('/') {
            rest = &after[tag_end + 1..];
            continue;
        }

        // Skip until the matching `</span>`, accounting for nested `<span>`.
        let mut cursor = &after[tag_end + 1..];
        let mut depth: usize = 1;
        while depth > 0 && !cursor.is_empty() {
            let next_open = cursor.find("<span");
            let next_close = cursor.find("</span>");
            match (next_open, next_close) {
                (_, None) => {
                    cursor = "";
                    break;
                }
                (Some(o), Some(c)) if o < c => {
                    let after_nested = &cursor[o + 5..];
                    if let Some(ch) = after_nested.chars().next()
                        && (ch.is_whitespace() || ch == '>')
                        && let Some(nested_end) = after_nested.find('>')
                    {
                        if !after_nested[..nested_end].trim_end().ends_with('/') {
                            depth += 1;
                        }
                        cursor = &after_nested[nested_end + 1..];
                    } else {
                        cursor = after_nested;
                    }
                }
                (_, Some(c)) => {
                    depth -= 1;
                    cursor = &cursor[c + 7..];
                }
            }
        }
        rest = cursor;
    }
    out.push_str(rest);
    out
}

fn extract_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let mut offset = 0;
    while let Some(found) = attrs[offset..].find(name) {
        let idx = offset + found;
        let boundary_ok = idx == 0 || bytes[idx - 1].is_ascii_whitespace();
        let eq_pos = idx + name.len();
        if boundary_ok
            && bytes.get(eq_pos) == Some(&b'=')
            && let Some(&q) = bytes.get(eq_pos + 1)
            && (q == b'"' || q == b'\'')
        {
            let val_start = eq_pos + 2;
            if let Some(end) = attrs[val_start..].find(q as char) {
                return Some(&attrs[val_start..val_start + end]);
            }
        }
        offset = idx + name.len();
    }
    None
}

fn parse_ttml_timestamp(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let val = if let Some(stripped) = s.strip_suffix("ms") {
        stripped.trim().parse::<f64>().ok().map(|ms| ms / 1000.0)
    } else if let Some(stripped) = s.strip_suffix('s') {
        stripped.trim().parse::<f64>().ok()
    } else if let Some(stripped) = s.strip_suffix('m') {
        stripped.trim().parse::<f64>().ok().map(|m| m * 60.0)
    } else if let Some(stripped) = s.strip_suffix('h') {
        stripped.trim().parse::<f64>().ok().map(|h| h * 3600.0)
    } else {
        let mut parts = s.split(':');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(p0), None, None, None) => p0.parse::<f64>().ok(),
            (Some(p0), Some(p1), None, None) => {
                let mins = p0.parse::<f64>().ok()?;
                let secs = p1.parse::<f64>().ok()?;
                if mins.is_finite() && mins >= 0.0 && secs.is_finite() && secs >= 0.0 {
                    Some(mins * 60.0 + secs)
                } else {
                    None
                }
            }
            (Some(p0), Some(p1), Some(p2), None) => {
                let hours = p0.parse::<f64>().ok()?;
                let mins = p1.parse::<f64>().ok()?;
                let secs = p2.parse::<f64>().ok()?;
                if hours.is_finite()
                    && hours >= 0.0
                    && mins.is_finite()
                    && mins >= 0.0
                    && secs.is_finite()
                    && secs >= 0.0
                {
                    Some(hours * 3600.0 + mins * 60.0 + secs)
                } else {
                    None
                }
            }
            _ => None,
        }
    }?;

    if val.is_finite() && val >= 0.0 {
        Some(val)
    } else {
        None
    }
}

fn strip_xml_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after_lt = &rest[lt + 1..];
        let Some(gt) = after_lt.find('>') else {
            break;
        };
        let tag = after_lt[..gt].trim();
        let tag_lower = tag.trim_start_matches('/').to_ascii_lowercase();
        if tag_lower == "br"
            || tag_lower.starts_with("br/")
            || tag_lower.starts_with("br ")
        {
            out.push(' ');
        }
        rest = &after_lt[gt + 1..];
    }
    out.push_str(rest);
    out
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp_idx) = rest.find('&') {
        out.push_str(&rest[..amp_idx]);
        let after_amp = &rest[amp_idx + 1..];
        if let Some(semi_rel) = after_amp.find(';').filter(|&n| n > 0 && n <= 12) {
            let entity = &after_amp[..semi_rel];
            let decoded: Option<&str> = match entity {
                "apos" => Some("'"),
                "quot" => Some("\""),
                "lt" => Some("<"),
                "gt" => Some(">"),
                "nbsp" => Some(" "),
                "mdash" => Some("\u{2014}"),
                "ndash" => Some("\u{2013}"),
                "hellip" => Some("\u{2026}"),
                "amp" => Some("&"),
                _ => None,
            };
            if let Some(ch_str) = decoded {
                out.push_str(ch_str);
                rest = &after_amp[semi_rel + 1..];
                continue;
            }
            if let Some(num_body) = entity.strip_prefix('#') {
                let code = if let Some(hex) = num_body.strip_prefix('x').or_else(|| num_body.strip_prefix('X')) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    num_body.parse::<u32>().ok()
                };
                if let Some(ch) = code.and_then(char::from_u32) {
                    out.push(ch);
                    rest = &after_amp[semi_rel + 1..];
                    continue;
                }
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

/// Compare two albums by release date / year descending (newest first, missing last).
pub fn compare_albums_by_release_desc(a: &Album, b: &Album) -> std::cmp::Ordering {
    let key_a = a
        .release_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| a.release_year.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("");
    let key_b = b
        .release_date
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| b.release_year.as_deref().map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("");
    key_b.cmp(key_a)
}

/// Select a bounded window of track indices for queue creation.
///
/// When `shuffle == true` and `len > max_window`, samples across the entire `[0, len)` range
/// (keeping `start_index` at position 0 when `Some(idx)` is provided). Returns `(selected_indices, adj_start_index)`.
pub fn compute_queue_selection(
    len: usize,
    start_index: Option<usize>,
    shuffle: bool,
    max_window: usize,
    seed: u64,
) -> (Vec<usize>, usize) {
    if len == 0 || max_window == 0 {
        return (Vec::new(), 0);
    }

    if !shuffle {
        let clamped_idx = start_index.unwrap_or(0).min(len - 1);
        if len <= max_window {
            return ((0..len).collect(), clamped_idx);
        }
        let start = clamped_idx.saturating_sub(25).min(len - max_window);
        let end = start + max_window;
        return ((start..end).collect(), clamped_idx - start);
    }

    let mut indices: Vec<usize> = (0..len).collect();
    let mut state = if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed };
    let mut next_rand = || -> usize {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize
    };

    if let Some(pinned) = start_index.map(|idx| idx.min(len - 1)) {
        indices.swap(0, pinned);
        for i in 1..len {
            let j = i + (next_rand() % (len - i));
            indices.swap(i, j);
        }
    } else {
        for i in 0..len {
            let j = i + (next_rand() % (len - i));
            indices.swap(i, j);
        }
    }

    indices.truncate(max_window);
    (indices, 0)
}

/// Find the active lyric line index for synced lyrics; returns `None` when unsynced.
pub fn active_lyric_index(lines: &[LyricLine], is_synced: bool, now_secs: f64) -> Option<usize> {
    if !is_synced || lines.is_empty() || !now_secs.is_finite() {
        return None;
    }
    lines
        .iter()
        .enumerate()
        .rev()
        .find(|(_, line)| now_secs >= line.begin_secs)
        .map(|(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_duration_secs() {
        assert_eq!(format_duration_shared(-1.0), "0:00");
        assert_eq!(format_duration_shared(0.0), "0:00");
        assert_eq!(format_duration_shared(65.9), "1:05");
        assert_eq!(format_duration_shared(320.357), "5:20");
        assert_eq!(format_duration_shared(3661.0), "1:01:01");
        assert_eq!(format_row_index_shared(42), "42");
    }

    #[test]
    fn test_format_release_date() {
        assert_eq!(format_release_date("2026-12-11"), "Dec 11, 2026");
        assert_eq!(format_release_date("2026-12-04"), "Dec 4, 2026");
        assert_eq!(format_release_date("2026-01-09T00:00:00Z"), "Jan 9, 2026");
        assert_eq!(format_release_date("2026-07"), "Jul 2026");
        assert_eq!(format_release_date("2026"), "2026");
        assert_eq!(format_release_date("Unknown"), "Unknown");
    }

    #[test]
    fn test_artwork_url_for_size() {
        let tpl = "https://is1-ssl.mzstatic.com/image/thumb/Music/test.jpg/{w}x{h}bb.jpg";
        assert_eq!(
            artwork_url_for_size(tpl, 300),
            "https://is1-ssl.mzstatic.com/image/thumb/Music/test.jpg/300x300bb.jpg"
        );
        let fixed = "https://example.com/cover.jpg";
        assert_eq!(artwork_url_for_size(fixed, 300), fixed);
        let proto_rel = "//example.com/{w}x{h}.jpg";
        assert_eq!(
            artwork_url_for_size(proto_rel, 128),
            "https://example.com/128x128.jpg"
        );
    }

    #[test]
    fn test_parse_ttml_lyrics() {
        let ttml = r#"
        <tt xmlns="http://www.w3.org/ns/ttml">
          <body>
            <div>
              <p begin="00:00:12.500" end="00:00:16.250">One &amp; more time</p>
              <p begin="1:02.5" end="1:06.0"><span begin="1:02.5">We&apos;re</span> <span>gonna</span> celebrate</p>
              <p begin="12.0s" end="15.5s">&quot;Music&quot; &lt;3&gt;</p>
              <p begin="00:02:00.000" end="00:02:01.000">   </p>
            </div>
          </body>
        </tt>
        "#;
        let (lines, is_synced) = parse_ttml_lyrics(ttml);
        assert!(is_synced);
        assert_eq!(lines.len(), 3);
        assert!((lines[0].begin_secs - 12.5).abs() < 1e-6);
        assert!((lines[0].end_secs - 16.25).abs() < 1e-6);
        assert_eq!(lines[0].text, "One & more time");

        assert!((lines[1].begin_secs - 62.5).abs() < 1e-6);
        assert!((lines[1].end_secs - 66.0).abs() < 1e-6);
        assert_eq!(lines[1].text, "We're gonna celebrate");

        assert!((lines[2].begin_secs - 12.0).abs() < 1e-6);
        assert_eq!(lines[2].text, "\"Music\" <3>");
    }

    #[test]
    fn test_playback_state_deserialization_and_mapping() {
        assert_eq!(PlaybackState::from_musickit_code(0), PlaybackState::None);
        assert_eq!(PlaybackState::from_musickit_code(2), PlaybackState::Playing);
        assert_eq!(PlaybackState::from_musickit_code(3), PlaybackState::Paused);
        assert_eq!(PlaybackState::from_musickit_code(8), PlaybackState::Waiting);
        assert_eq!(PlaybackState::from_musickit_code(10), PlaybackState::Completed);
        assert_eq!(PlaybackState::from_musickit_code(99), PlaybackState::None);

        let snap_json = r#"{
            "state": "playing",
            "now_playing": {
                "id": "697195462",
                "catalog_id": "697195462",
                "play_id": "697195462",
                "title": "One More Time",
                "artist": "Daft Punk",
                "album": "Discovery",
                "duration_ms": 320357
            },
            "current_time_secs": 42.5,
            "duration_secs": 320.357,
            "volume": 0.8,
            "shuffle": "songs",
            "repeat": "all",
            "queue": [],
            "queue_position": 0
        }"#;
        let snap: PlaybackSnapshot = serde_json::from_str(snap_json).unwrap();
        assert_eq!(snap.state, PlaybackState::Playing);
        assert_eq!(snap.shuffle, ShuffleMode::Songs);
        assert_eq!(snap.repeat, RepeatMode::All);
        assert_eq!(snap.now_playing.unwrap().title, "One More Time");
    }

    #[test]
    fn test_parse_ttml_lyrics_edge_cases() {
        assert_eq!(parse_ttml_timestamp("-5s"), None);
        assert_eq!(parse_ttml_timestamp("NaNs"), None);
        assert_eq!(parse_ttml_timestamp("1500ms"), Some(1.5));
        assert_eq!(parse_ttml_timestamp("1.5m"), Some(90.0));
        assert_eq!(parse_ttml_timestamp("1h"), Some(3600.0));

        let ttml = r#"
        <tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:itunes="http://itunes.apple.com/lyric-ttml-extensions" itunes:timing="Line">
          <body>
            <div>
              <p begin="1500ms" end="2.5s">Fast <span ttm:role="x-translation">ignored</span> &amp;lt;tag&amp;gt;<br/>line</p>
              <p begin="1.5m" end="1h"><span ttm:role="x-roman">romaji</span>It&#39;s &#x27;ok&#x27;</p>
              <p begin="-5s" end="10s">Negative fallback</p>
              <p begin="NaNs" end="10s">NaN fallback</p>
              <p begin="00:05.0" end="00:06.0"/>
              <p><span begin="00:08.5" end="00:10.0">Span timestamp fallback</span></p>
            </div>
          </body>
        </tt>
        "#;
        let (lines, is_synced) = parse_ttml_lyrics(ttml);
        assert!(is_synced);
        assert_eq!(lines.len(), 5);
        assert!((lines[0].begin_secs - 1.5).abs() < 1e-6);
        assert!((lines[0].end_secs - 2.5).abs() < 1e-6);
        assert_eq!(lines[0].text, "Fast &lt;tag&gt; line");

        assert!((lines[1].begin_secs - 90.0).abs() < 1e-6);
        assert!((lines[1].end_secs - 3600.0).abs() < 1e-6);
        assert_eq!(lines[1].text, "It's 'ok'");

        assert_eq!(lines[2].text, "Negative fallback");
        assert!((lines[2].begin_secs - 0.0).abs() < 1e-6);
        assert_eq!(lines[3].text, "NaN fallback");
        assert!((lines[3].begin_secs - 0.0).abs() < 1e-6);

        assert!((lines[4].begin_secs - 8.5).abs() < 1e-6);
        assert!((lines[4].end_secs - 10.0).abs() < 1e-6);
        assert_eq!(lines[4].text, "Span timestamp fallback");

        let unsynced_ttml = r#"
        <tt xmlns:itunes="http://itunes.apple.com/lyric-ttml-extensions" itunes:timing="None">
          <body><div><p>Plain static verse</p><p>Second line</p></div></body>
        </tt>
        "#;
        let (ulines, u_synced) = parse_ttml_lyrics(unsynced_ttml);
        assert!(!u_synced);
        assert_eq!(ulines.len(), 2);
        assert_eq!(ulines[0].text, "Plain static verse");
    }

    #[test]
    fn test_track_matches_track() {
        let lib_track = Track {
            id: "i.abc123".into(),
            catalog_id: Some("998877".into()),
            play_id: "i.abc123".into(),
            title: "Veridis Quo".into(),
            artist: "Daft Punk".into(),
            is_library: true,
            ..Default::default()
        };
        let cat_track = Track {
            id: "998877".into(),
            catalog_id: Some("998877".into()),
            play_id: "998877".into(),
            title: "Veridis Quo".into(),
            artist: "Daft Punk".into(),
            is_library: false,
            ..Default::default()
        };
        let same_play = Track {
            id: "different".into(),
            play_id: "i.abc123".into(),
            ..Default::default()
        };
        let other = Track {
            id: "555555".into(),
            play_id: "555555".into(),
            catalog_id: Some("555555".into()),
            ..Default::default()
        };

        assert!(lib_track.matches_track(&cat_track));
        assert!(cat_track.matches_track(&lib_track));
        assert!(lib_track.matches_track(&same_play));
        assert!(!lib_track.matches_track(&other));
    }

    #[test]
    fn test_compare_albums_by_release_desc() {
        let newer = Album {
            id: "1".into(),
            release_date: Some("2026-12-01".into()),
            ..Default::default()
        };
        let older_year = Album {
            id: "2".into(),
            release_year: Some("2025".into()),
            ..Default::default()
        };
        let undated = Album {
            id: "3".into(),
            ..Default::default()
        };
        let mut albums = [undated.clone(), older_year.clone(), newer.clone()];
        albums.sort_by(compare_albums_by_release_desc);
        assert_eq!(albums[0].id, "1");
        assert_eq!(albums[1].id, "2");
        assert_eq!(albums[2].id, "3");
    }

    #[test]
    fn test_compute_queue_selection() {
        assert_eq!(compute_queue_selection(0, Some(0), false, 100, 1), (Vec::new(), 0));
        assert_eq!(compute_queue_selection(10, Some(0), false, 0, 1), (Vec::new(), 0));

        // Large list unshuffled windows around start_index.
        let (sel, adj) = compute_queue_selection(1000, Some(500), false, 100, 1);
        assert_eq!(sel.len(), 100);
        assert_eq!(sel[adj], 500);
        assert_eq!(sel[0], 475);

        // Shuffled preserves start_index at index 0 deterministically.
        let (shuf_a, shuf_adj_a) = compute_queue_selection(50, Some(17), true, 20, 42);
        let (shuf_b, shuf_adj_b) = compute_queue_selection(50, Some(17), true, 20, 42);
        assert_eq!(shuf_adj_a, 0);
        assert_eq!(shuf_adj_b, 0);
        assert_eq!(shuf_a, shuf_b);
        assert_eq!(shuf_a.len(), 20);
        assert_eq!(shuf_a[0], 17);
    }

    #[test]
    fn test_active_lyric_index() {
        let lines = vec![
            LyricLine {
                begin_secs: 5.0,
                end_secs: 10.0,
                text: "First".into(),
            },
            LyricLine {
                begin_secs: 12.0,
                end_secs: 18.0,
                text: "Second".into(),
            },
        ];
        assert_eq!(active_lyric_index(&lines, false, 13.0), None);
        assert_eq!(active_lyric_index(&lines, true, f64::NAN), None);
        assert_eq!(active_lyric_index(&lines, true, 2.0), None);
        assert_eq!(active_lyric_index(&lines, true, 5.0), Some(0));
        assert_eq!(active_lyric_index(&lines, true, 12.5), Some(1));
    }

    #[test]
    fn test_artwork_cache_key_u64() {
        let u = "https://example.com/{w}x{h}.jpg";
        let h1 = artwork_cache_key_u64(u, 300);
        let h2 = artwork_cache_key_u64(u, 300);
        let h3 = artwork_cache_key_u64(u, 128);
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert_eq!(artwork_cache_key(u, 300), format!("{h1:016x}_300"));
        assert_eq!(effective_artwork_bucket(u, 300), 300);

        let fixed = "https://is1-ssl.mzstatic.com/image/thumb/gen/1200x1200AM.jpg";
        assert_eq!(effective_artwork_bucket(fixed, 80), 0);
        assert_eq!(effective_artwork_bucket(fixed, 300), 0);
        assert_eq!(artwork_cache_key_u64(fixed, 80), artwork_cache_key_u64(fixed, 300));
        assert_eq!(artwork_cache_key(fixed, 80), artwork_cache_key(fixed, 300));
        assert!(artwork_cache_key(fixed, 80).ends_with("_0"));
    }
}
