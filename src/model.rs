use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Track {
    pub id: String,
    pub catalog_id: Option<String>,
    pub play_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: Option<String>,
    pub artist_id: Option<String>,
    pub duration_ms: u64,
    pub artwork_url: Option<String>,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub artwork_url: Option<String>,
    pub release_year: Option<String>,
    pub release_date: Option<String>,
    pub is_single: bool,
    pub track_count: u32,
    pub genre: Option<String>,
    pub is_library: bool,
    pub editorial_notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub artwork_url: Option<String>,
    pub is_library: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub curator: Option<String>,
    pub description: Option<String>,
    pub artwork_url: Option<String>,
    pub is_library: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SearchResults {
    pub query: String,
    pub songs: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<Artist>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct RecommendationGroup {
    pub id: String,
    pub title: String,
    pub albums: Vec<Album>,
    pub playlists: Vec<Playlist>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HomeFeed {
    pub recently_played_albums: Vec<Album>,
    pub recently_played_playlists: Vec<Playlist>,
    pub recently_played_tracks: Vec<Track>,
    pub recommendations: Vec<RecommendationGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ChartsFeed {
    pub songs: Vec<Track>,
    pub albums: Vec<Album>,
    pub playlists: Vec<Playlist>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct NewReleasesFeed {
    pub for_you: Vec<Album>,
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
        tracks: Vec<Track>,
    },
    Playlist {
        playlist: Playlist,
        tracks: Vec<Track>,
    },
    Artist {
        artist: Artist,
        top_songs: Vec<Track>,
        albums: Vec<Album>,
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
    pub queue: Vec<Track>,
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
            queue: Vec::new(),
            queue_position: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricLine {
    pub begin_secs: f64,
    pub end_secs: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TrackLyrics {
    pub track_id: String,
    pub lines: Vec<LyricLine>,
    pub is_synced: bool,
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
        shuffle: bool,
    },
    PlayContainer {
        kind: ContainerKind,
        id: String,
        shuffle: bool,
    },
    PlayQueueIndex(usize),
    PlayNext(String),
    #[allow(dead_code)]
    PlayLater(String),
    Search(String),
    FetchCharts,
    FetchHome,
    FetchNewReleases,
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
        catalog_id: String,
    },
    AddToLibrary {
        kind: LibraryItemKind,
        id: String,
    },
    RequestArtwork {
        url: String,
        size: u32,
    },
    StartSignIn,
    CancelSignIn,
    SignOut,
    RaiseWindow,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum BackendEvent {
    EngineStatus(EngineStatus),
    AuthChanged {
        is_authorized: bool,
        storefront_id: String,
    },
    PlaybackUpdated(PlaybackSnapshot),
    PlaybackTimeUpdated {
        current_time_secs: f64,
        duration_secs: f64,
    },
    HomeLoaded(HomeFeed),
    NewReleasesLoaded(NewReleasesFeed),
    ChartsLoaded(ChartsFeed),
    SearchCompleted(SearchResults),
    LibrarySongsLoaded(Vec<Track>),
    LibraryAlbumsLoaded(Vec<Album>),
    LibraryArtistsLoaded(Vec<Artist>),
    LibraryPlaylistsLoaded(Vec<Playlist>),
    DetailLoaded {
        request_id: String,
        detail: DetailContent,
    },
    LyricsLoaded(TrackLyrics),
    ArtworkReady {
        cache_key: String,
        path: PathBuf,
    },
    Notification {
        message: String,
        is_error: bool,
    },
    RaiseWindowRequested,
}

/// Format seconds into `m:ss` or `h:mm:ss`.
pub fn format_duration_secs(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0:00".to_string();
    }
    let total = secs.floor() as u64;
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Format an ISO release date string (e.g. `2026-12-11`) into a human-friendly date.
pub fn format_release_date(raw: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let date_part = trimmed.split('T').next().unwrap_or("").trim();
    let parts: Vec<&str> = date_part.split('-').collect();
    match parts.as_slice() {
        [year, month_str, day_str] if year.len() == 4 => {
            if let (Ok(month), Ok(day)) = (month_str.parse::<usize>(), day_str.parse::<u32>())
                && (1..=12).contains(&month)
                && (1..=31).contains(&day)
            {
                return format!("{} {}, {}", MONTHS[month - 1], day, year);
            }
            trimmed.to_string()
        }
        [year, month_str] if year.len() == 4 => {
            if let Ok(month) = month_str.parse::<usize>()
                && (1..=12).contains(&month)
            {
                return format!("{} {}", MONTHS[month - 1], year);
            }
            trimmed.to_string()
        }
        _ => trimmed.to_string(),
    }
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

/// Deterministic cache key for an artwork template + size pair.
pub fn artwork_cache_key(template: &str, size: u32) -> String {
    let resolved = artwork_url_for_size(template, size);
    let hash = fnv1a_64(resolved.as_bytes());
    format!("{hash:016x}_{size}")
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Parse Apple Music TTML timed lyrics into ordered `LyricLine` items.
pub fn parse_ttml_lyrics(ttml: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();
    let mut rest = ttml;

    while let Some(p_start) = rest.find("<p") {
        let after_p = &rest[p_start + 2..];
        // Ensure `<p` is a `<p>` or `<p ...>` tag and not `<param` etc.
        if let Some(first) = after_p.chars().next()
            && !first.is_whitespace()
            && first != '>'
        {
            rest = after_p;
            continue;
        }

        let Some(tag_end) = after_p.find('>') else {
            break;
        };
        let attrs = &after_p[..tag_end];
        let body_and_rest = &after_p[tag_end + 1..];

        let Some(close_idx) = body_and_rest.find("</p>") else {
            break;
        };
        let raw_body = &body_and_rest[..close_idx];
        rest = &body_and_rest[close_idx + 4..];

        let begin_secs = extract_attr(attrs, "begin")
            .and_then(parse_ttml_timestamp)
            .unwrap_or(0.0);
        let end_secs = extract_attr(attrs, "end")
            .and_then(parse_ttml_timestamp)
            .unwrap_or(begin_secs + 4.0);

        let cleaned = decode_xml_entities(&strip_xml_tags(raw_body));
        let normalized = cleaned
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");

        if !normalized.is_empty() {
            lines.push(LyricLine {
                begin_secs,
                end_secs: end_secs.max(begin_secs),
                text: normalized,
            });
        }
    }

    lines
}

fn extract_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let pattern_dq = format!("{name}=\"");
    if let Some(idx) = attrs.find(&pattern_dq) {
        let val_start = idx + pattern_dq.len();
        if let Some(end) = attrs[val_start..].find('"') {
            return Some(&attrs[val_start..val_start + end]);
        }
    }
    let pattern_sq = format!("{name}='");
    if let Some(idx) = attrs.find(&pattern_sq) {
        let val_start = idx + pattern_sq.len();
        if let Some(end) = attrs[val_start..].find('\'') {
            return Some(&attrs[val_start..val_start + end]);
        }
    }
    None
}

fn parse_ttml_timestamp(raw: &str) -> Option<f64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(stripped) = s.strip_suffix('s') {
        return stripped.trim().parse::<f64>().ok();
    }
    if let Some(stripped) = s.strip_suffix("ms") {
        return stripped.trim().parse::<f64>().ok().map(|ms| ms / 1000.0);
    }
    let parts: Vec<&str> = s.split(':').collect();
    match parts.len() {
        1 => parts[0].parse::<f64>().ok(),
        2 => {
            let mins = parts[0].parse::<f64>().ok()?;
            let secs = parts[1].parse::<f64>().ok()?;
            Some(mins * 60.0 + secs)
        }
        3 => {
            let hours = parts[0].parse::<f64>().ok()?;
            let mins = parts[1].parse::<f64>().ok()?;
            let secs = parts[2].parse::<f64>().ok()?;
            Some(hours * 3600.0 + mins * 60.0 + secs)
        }
        _ => None,
    }
}

fn strip_xml_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_xml_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_duration_secs() {
        assert_eq!(format_duration_secs(-1.0), "0:00");
        assert_eq!(format_duration_secs(0.0), "0:00");
        assert_eq!(format_duration_secs(65.9), "1:05");
        assert_eq!(format_duration_secs(320.357), "5:20");
        assert_eq!(format_duration_secs(3661.0), "1:01:01");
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
        let lines = parse_ttml_lyrics(ttml);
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
}
