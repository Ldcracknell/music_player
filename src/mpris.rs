use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use anyhow::{Context, Result};
use gpui::SharedString;
use mpris_server::zbus::{self, fdo};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus, PlayerInterface, Property, RootInterface,
    Server, Signal, Time, TrackId, Volume,
};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, warn};

use crate::model::{
    BackendCommand, PlaybackSnapshot, PlaybackState, RepeatMode, Track, artwork_url_for_size,
};

const TRACK_ID_PREFIX: &str = "/org/mpris/MediaPlayer2/Track/";

#[derive(Debug, Clone, PartialEq, Eq)]
struct MprisTrack {
    play_id: SharedString,
    track_id: TrackId,
    title: SharedString,
    artist: SharedString,
    album: SharedString,
    track_number: u32,
    duration_ms: u64,
}

impl MprisTrack {
    fn from_track(track: &Track) -> Self {
        let play_id_str = track.effective_play_id();
        Self {
            play_id: SharedString::from(play_id_str.to_string()),
            track_id: sanitize_track_id(play_id_str),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            track_number: track.track_number,
            duration_ms: track.duration_ms,
        }
    }
}

#[derive(Debug, Clone)]
struct MprisState {
    state: PlaybackState,
    stable_playing: bool,
    now_playing: Option<Arc<MprisTrack>>,
    current_time_secs: f64,
    duration_secs: f64,
    volume: f64,
    shuffle: bool,
    repeat: RepeatMode,
    queue_len: usize,
    queue_position: usize,
    updated_at: Option<Instant>,
    artwork_uri: Option<Arc<str>>,
    last_artwork_path: Option<PathBuf>,
    cached_metadata: Metadata,
}

impl Default for MprisState {
    fn default() -> Self {
        Self {
            state: PlaybackState::None,
            stable_playing: false,
            now_playing: None,
            current_time_secs: 0.0,
            duration_secs: 0.0,
            volume: 0.75,
            shuffle: false,
            repeat: RepeatMode::None,
            queue_len: 0,
            queue_position: 0,
            updated_at: None,
            artwork_uri: None,
            last_artwork_path: None,
            cached_metadata: Metadata::builder().trackid(TrackId::NO_TRACK).build(),
        }
    }
}

impl MprisState {
    #[inline]
    fn interpolated_position_secs_at(&self, now: Instant) -> f64 {
        let mut pos = self.current_time_secs;
        if self.state.is_playing()
            && let Some(updated_at) = self.updated_at
        {
            pos += now.saturating_duration_since(updated_at).as_secs_f64();
        }
        if self.duration_secs > 0.0 {
            pos.clamp(0.0, self.duration_secs)
        } else {
            pos.max(0.0)
        }
    }

    fn interpolated_position_secs(&self) -> f64 {
        self.interpolated_position_secs_at(Instant::now())
    }

    fn current_track_id(&self) -> TrackId {
        self.now_playing
            .as_ref()
            .map(|t| t.track_id.clone())
            .unwrap_or(TrackId::NO_TRACK)
    }

    fn effective_duration_ms(&self) -> i64 {
        self.now_playing
            .as_ref()
            .map(|t| {
                if t.duration_ms > 0 {
                    t.duration_ms as i64
                } else {
                    (self.duration_secs * 1000.0).max(0.0) as i64
                }
            })
            .unwrap_or(0)
    }

    fn capabilities(&self) -> (bool, bool, bool, bool, bool) {
        let has_track = self.now_playing.is_some();
        let can_next = has_track
            && (self.queue_position + 1 < self.queue_len || self.repeat == RepeatMode::All);
        let can_prev = has_track;
        let can_play = has_track;
        let can_pause = has_track;
        let can_seek = has_track && self.duration_secs > 0.0;
        (can_next, can_prev, can_play, can_pause, can_seek)
    }

    fn rebuild_metadata(&mut self) {
        self.cached_metadata = build_metadata(
            self.now_playing.as_deref(),
            self.duration_secs,
            self.artwork_uri.as_deref(),
        );
    }
}

pub struct MprisPlayer {
    state: Arc<RwLock<MprisState>>,
    cmd_tx: UnboundedSender<BackendCommand>,
}

pub fn path_to_file_uri(path: &Path) -> String {
    let bytes = path.as_os_str().as_encoded_bytes();
    let mut uri = String::with_capacity("file://".len() + bytes.len());
    uri.push_str("file://");
    for &b in bytes {
        if matches!(
            b,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/'
        ) {
            uri.push(b as char);
        } else {
            let _ = write!(uri, "%{b:02X}");
        }
    }
    uri
}

fn sanitize_track_id(raw_id: &str) -> TrackId {
    let mut path = String::with_capacity(TRACK_ID_PREFIX.len() + raw_id.len().max(1));
    path.push_str(TRACK_ID_PREFIX);
    if raw_id.is_empty() {
        path.push('0');
    } else {
        for ch in raw_id.chars() {
            path.push(if ch.is_ascii_alphanumeric() { ch } else { '_' });
        }
    }
    TrackId::try_from(path).unwrap_or(TrackId::NO_TRACK)
}

fn effective_playback_status(state: PlaybackState, stable_playing: bool) -> PlaybackStatus {
    match state {
        PlaybackState::Playing => PlaybackStatus::Playing,
        PlaybackState::Paused => PlaybackStatus::Paused,
        PlaybackState::Loading
        | PlaybackState::Waiting
        | PlaybackState::Seeking
        | PlaybackState::Stalled => {
            if stable_playing {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            }
        }
        _ => PlaybackStatus::Stopped,
    }
}

fn loop_status_from_repeat(repeat: RepeatMode) -> LoopStatus {
    match repeat {
        RepeatMode::None => LoopStatus::None,
        RepeatMode::One => LoopStatus::Track,
        RepeatMode::All => LoopStatus::Playlist,
    }
}

fn build_metadata(
    track: Option<&MprisTrack>,
    duration_secs: f64,
    artwork_uri: Option<&str>,
) -> Metadata {
    let Some(track) = track else {
        return Metadata::builder().trackid(TrackId::NO_TRACK).build();
    };
    let len_ms = if track.duration_ms > 0 {
        track.duration_ms as i64
    } else {
        (duration_secs * 1000.0).max(0.0) as i64
    };

    let mut builder = Metadata::builder()
        .trackid(track.track_id.clone())
        .title(track.title.as_ref())
        .artist([track.artist.as_ref()])
        .album(track.album.as_ref());

    if track.track_number > 0 {
        builder = builder.track_number(track.track_number.min(i32::MAX as u32) as i32);
    }
    if len_ms > 0 {
        builder = builder.length(Time::from_millis(len_ms));
    }
    if let Some(uri) = artwork_uri {
        builder = builder.art_url(uri);
    }
    builder.build()
}

impl RootInterface for MprisPlayer {
    async fn raise(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::RaiseWindow);
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::QuitApp);
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn set_fullscreen(&self, _fullscreen: bool) -> zbus::Result<()> {
        Ok(())
    }

    async fn can_set_fullscreen(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn can_raise(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn has_track_list(&self) -> fdo::Result<bool> {
        Ok(false)
    }

    async fn identity(&self) -> fdo::Result<String> {
        Ok("Apple Music".to_string())
    }

    async fn desktop_entry(&self) -> fdo::Result<String> {
        Ok("apple-music-gpui".to_string())
    }

    async fn supported_uri_schemes(&self) -> fdo::Result<Vec<String>> {
        Ok(vec![])
    }

    async fn supported_mime_types(&self) -> fdo::Result<Vec<String>> {
        Ok(vec![])
    }
}

impl PlayerInterface for MprisPlayer {
    async fn next(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::Next);
        Ok(())
    }

    async fn previous(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::Previous);
        Ok(())
    }

    async fn pause(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::Pause);
        Ok(())
    }

    async fn play_pause(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::TogglePlayPause);
        Ok(())
    }

    async fn stop(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::Stop);
        Ok(())
    }

    async fn play(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::Play);
        Ok(())
    }

    async fn seek(&self, offset: Time) -> fdo::Result<()> {
        let (cur, dur) = self
            .state
            .read()
            .map(|s| (s.interpolated_position_secs(), s.duration_secs))
            .unwrap_or((0.0, 0.0));
        let target = cur + (offset.as_micros() as f64 / 1_000_000.0);
        if dur > 0.0 && target > dur {
            let _ = self.cmd_tx.send(BackendCommand::Next);
        } else {
            let _ = self.cmd_tx.send(BackendCommand::Seek(target.max(0.0)));
        }
        Ok(())
    }

    async fn set_position(&self, track_id: TrackId, position: Time) -> fdo::Result<()> {
        let (expected_id, dur) = self
            .state
            .read()
            .map(|s| (s.current_track_id(), s.duration_secs))
            .unwrap_or((TrackId::NO_TRACK, 0.0));
        if expected_id == TrackId::NO_TRACK || track_id != expected_id {
            return Ok(());
        }
        let secs = position.as_micros() as f64 / 1_000_000.0;
        if !secs.is_finite() || secs < 0.0 || (dur > 0.0 && secs > dur) {
            return Ok(());
        }
        let _ = self.cmd_tx.send(BackendCommand::Seek(secs));
        Ok(())
    }

    async fn open_uri(&self, _uri: String) -> fdo::Result<()> {
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        let status = self
            .state
            .read()
            .map(|s| effective_playback_status(s.state, s.stable_playing))
            .unwrap_or(PlaybackStatus::Stopped);
        Ok(status)
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        let repeat = self
            .state
            .read()
            .map(|s| s.repeat)
            .unwrap_or(RepeatMode::None);
        Ok(loop_status_from_repeat(repeat))
    }

    async fn set_loop_status(&self, loop_status: LoopStatus) -> zbus::Result<()> {
        let repeat = match loop_status {
            LoopStatus::None => RepeatMode::None,
            LoopStatus::Track => RepeatMode::One,
            LoopStatus::Playlist => RepeatMode::All,
        };
        let _ = self.cmd_tx.send(BackendCommand::SetRepeat(repeat));
        Ok(())
    }

    async fn rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn set_rate(&self, _rate: PlaybackRate) -> zbus::Result<()> {
        Ok(())
    }

    async fn shuffle(&self) -> fdo::Result<bool> {
        let on = self.state.read().map(|s| s.shuffle).unwrap_or(false);
        Ok(on)
    }

    async fn set_shuffle(&self, shuffle: bool) -> zbus::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::SetShuffle(shuffle));
        Ok(())
    }

    async fn metadata(&self) -> fdo::Result<Metadata> {
        let guard = self
            .state
            .read()
            .map_err(|_| fdo::Error::Failed("state lock poisoned".into()))?;
        Ok(guard.cached_metadata.clone())
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        let vol = self.state.read().map(|s| s.volume).unwrap_or(0.75);
        Ok(vol)
    }

    async fn set_volume(&self, volume: Volume) -> zbus::Result<()> {
        if volume.is_finite() {
            let _ = self
                .cmd_tx
                .send(BackendCommand::SetVolume(volume.clamp(0.0, 1.0)));
        }
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        let secs = self
            .state
            .read()
            .map(|s| s.interpolated_position_secs())
            .unwrap_or(0.0);
        Ok(Time::from_micros((secs.max(0.0) * 1_000_000.0) as i64))
    }

    async fn minimum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn maximum_rate(&self) -> fdo::Result<PlaybackRate> {
        Ok(1.0)
    }

    async fn can_go_next(&self) -> fdo::Result<bool> {
        Ok(self.state.read().map(|s| s.capabilities().0).unwrap_or(false))
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(self.state.read().map(|s| s.capabilities().1).unwrap_or(false))
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(self.state.read().map(|s| s.capabilities().2).unwrap_or(false))
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(self.state.read().map(|s| s.capabilities().3).unwrap_or(false))
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(self.state.read().map(|s| s.capabilities().4).unwrap_or(false))
    }

    async fn can_control(&self) -> fdo::Result<bool> {
        Ok(true)
    }
}

pub struct MprisService {
    server: Server<MprisPlayer>,
    state: Arc<RwLock<MprisState>>,
    last_status: PlaybackStatus,
    last_loop: LoopStatus,
    last_shuffle: bool,
    last_volume: f64,
    last_track_key: Option<SharedString>,
    last_artwork_uri: Option<Arc<str>>,
    last_duration_ms: i64,
    last_caps: (bool, bool, bool, bool, bool),
}

impl MprisService {
    pub async fn start(cmd_tx: UnboundedSender<BackendCommand>) -> Result<Self> {
        let state = Arc::new(RwLock::new(MprisState {
            volume: 0.75,
            ..Default::default()
        }));
        let player = MprisPlayer {
            state: state.clone(),
            cmd_tx,
        };
        let server = Server::new("apple_music_gpui", player)
            .await
            .context("register org.mpris.MediaPlayer2.apple_music_gpui on session D-Bus")?;
        debug!("MPRIS2 server registered on D-Bus");
        Ok(Self {
            server,
            state,
            last_status: PlaybackStatus::Stopped,
            last_loop: LoopStatus::None,
            last_shuffle: false,
            last_volume: 0.75,
            last_track_key: None,
            last_artwork_uri: None,
            last_duration_ms: 0,
            last_caps: (false, false, false, false, false),
        })
    }

    pub async fn update(&mut self, snapshot: &PlaybackSnapshot, artwork_path: Option<&Path>) {
        let now = Instant::now();
        let next_key = snapshot
            .now_playing
            .as_ref()
            .map(|t| SharedString::from(t.effective_play_id().to_string()));
        let track_changed = next_key != self.last_track_key;

        let mut seek_jump_target: Option<f64> = None;
        let mut changed_props: Vec<Property> = Vec::new();
        let mut next_art_uri_copy: Option<Arc<str>> = None;

        {
            let Ok(mut guard) = self.state.write() else {
                return;
            };
            if !track_changed && snapshot.now_playing.is_some() {
                let expected = guard.interpolated_position_secs_at(now);
                if (snapshot.current_time_secs - expected).abs() > 1.5 {
                    seek_jump_target = Some(snapshot.current_time_secs);
                }
            }
            match snapshot.state {
                PlaybackState::Playing => guard.stable_playing = true,
                PlaybackState::Paused
                | PlaybackState::Stopped
                | PlaybackState::Ended
                | PlaybackState::Completed
                | PlaybackState::None => guard.stable_playing = false,
                PlaybackState::Loading
                | PlaybackState::Waiting
                | PlaybackState::Seeking
                | PlaybackState::Stalled => {}
            }

            if let Some(p) = artwork_path {
                if guard.last_artwork_path.as_deref() != Some(p) {
                    guard.last_artwork_path = Some(p.to_path_buf());
                    guard.artwork_uri = Some(Arc::from(path_to_file_uri(p)));
                }
            } else if snapshot.now_playing.is_none() {
                guard.last_artwork_path = None;
                guard.artwork_uri = None;
            } else if track_changed {
                guard.last_artwork_path = None;
                guard.artwork_uri = snapshot
                    .now_playing
                    .as_ref()
                    .and_then(|t| t.artwork_url.as_deref())
                    .map(|url| artwork_url_for_size(url, 300))
                    .filter(|s| !s.is_empty())
                    .map(Arc::<str>::from);
            }

            if track_changed {
                guard.now_playing = snapshot
                    .now_playing
                    .as_ref()
                    .map(|t| Arc::new(MprisTrack::from_track(t)));
            }

            guard.state = snapshot.state;
            guard.current_time_secs = snapshot.current_time_secs;
            guard.duration_secs = snapshot.duration_secs;
            guard.volume = snapshot.volume;
            guard.shuffle = snapshot.shuffle.is_on();
            guard.repeat = snapshot.repeat;
            guard.queue_len = snapshot.queue.len();
            guard.queue_position = snapshot.queue_position;
            guard.updated_at = Some(now);

            let duration_ms = guard.effective_duration_ms();
            let art_changed = guard.artwork_uri != self.last_artwork_uri;
            let meta_changed = track_changed
                || art_changed
                || (duration_ms - self.last_duration_ms).abs() >= 500
                || ((duration_ms == 0) != (self.last_duration_ms == 0));

            if meta_changed {
                guard.rebuild_metadata();
                next_art_uri_copy = guard.artwork_uri.clone();
                changed_props.push(Property::Metadata(guard.cached_metadata.clone()));
            }

            let status = effective_playback_status(guard.state, guard.stable_playing);
            if status != self.last_status {
                self.last_status = status;
                changed_props.push(Property::PlaybackStatus(status));
            }

            let loop_status = loop_status_from_repeat(guard.repeat);
            if loop_status != self.last_loop {
                self.last_loop = loop_status;
                changed_props.push(Property::LoopStatus(loop_status));
            }

            if guard.shuffle != self.last_shuffle {
                self.last_shuffle = guard.shuffle;
                changed_props.push(Property::Shuffle(guard.shuffle));
            }

            if (guard.volume - self.last_volume).abs() >= 0.02
                || ((guard.volume == 0.0 || guard.volume == 1.0)
                    && (guard.volume - self.last_volume).abs() > 0.0001)
            {
                self.last_volume = guard.volume;
                changed_props.push(Property::Volume(guard.volume));
            }

            let caps = guard.capabilities();
            if caps.0 != self.last_caps.0 {
                changed_props.push(Property::CanGoNext(caps.0));
            }
            if caps.1 != self.last_caps.1 {
                changed_props.push(Property::CanGoPrevious(caps.1));
            }
            if caps.2 != self.last_caps.2 {
                changed_props.push(Property::CanPlay(caps.2));
            }
            if caps.3 != self.last_caps.3 {
                changed_props.push(Property::CanPause(caps.3));
            }
            if caps.4 != self.last_caps.4 {
                changed_props.push(Property::CanSeek(caps.4));
            }
            self.last_caps = caps;

            if meta_changed {
                self.last_track_key = next_key;
                self.last_artwork_uri = next_art_uri_copy;
                self.last_duration_ms = duration_ms;
            }
        }

        if !changed_props.is_empty()
            && let Err(err) = self.server.properties_changed(changed_props).await
        {
            warn!("MPRIS properties_changed failed: {err}");
        }
        if let Some(secs) = seek_jump_target {
            self.emit_seeked(secs).await;
        }
    }

    pub async fn update_time(
        &mut self,
        current_time_secs: f64,
        duration_secs: f64,
        explicit_seek: bool,
    ) {
        let now = Instant::now();
        let mut seeked_to: Option<f64> = if explicit_seek {
            Some(current_time_secs)
        } else {
            None
        };
        let mut changed_props: Vec<Property> = Vec::new();

        {
            let Ok(mut guard) = self.state.write() else {
                return;
            };
            if !explicit_seek && guard.now_playing.is_some() {
                let expected = guard.interpolated_position_secs_at(now);
                if (current_time_secs - expected).abs() > 1.5 {
                    seeked_to = Some(current_time_secs);
                }
            }
            guard.current_time_secs = current_time_secs;
            if duration_secs > 0.0 {
                guard.duration_secs = duration_secs;
            }
            guard.updated_at = Some(now);

            let can_seek = guard.capabilities().4;
            if can_seek != self.last_caps.4 {
                self.last_caps.4 = can_seek;
                changed_props.push(Property::CanSeek(can_seek));
            }

            let duration_ms = guard.effective_duration_ms();
            if guard
                .now_playing
                .as_ref()
                .is_some_and(|t| t.duration_ms == 0)
                && ((duration_ms - self.last_duration_ms).abs() >= 500
                    || (duration_ms > 0 && self.last_duration_ms == 0))
            {
                self.last_duration_ms = duration_ms;
                guard.rebuild_metadata();
                changed_props.push(Property::Metadata(guard.cached_metadata.clone()));
            }
        }

        if !changed_props.is_empty()
            && let Err(err) = self.server.properties_changed(changed_props).await
        {
            warn!("MPRIS time properties_changed failed: {err}");
        }
        if let Some(secs) = seeked_to {
            self.emit_seeked(secs).await;
        }
    }

    pub async fn update_volume(&mut self, volume: f64) {
        let vol = volume.clamp(0.0, 1.0);
        if let Ok(mut guard) = self.state.write() {
            guard.volume = vol;
        }
        if (vol - self.last_volume).abs() >= 0.02
            || ((vol == 0.0 || vol == 1.0) && (self.last_volume - vol).abs() > 0.0001)
        {
            self.last_volume = vol;
            if let Err(err) = self
                .server
                .properties_changed([Property::Volume(vol)])
                .await
            {
                warn!("MPRIS volume update failed: {err}");
            }
        }
    }

    pub async fn update_artwork(&mut self, track_play_id: &str, path: &Path) {
        let meta = {
            let Ok(mut guard) = self.state.write() else {
                return;
            };
            let matches = guard
                .now_playing
                .as_ref()
                .is_some_and(|t| t.play_id == track_play_id);
            if !matches || guard.last_artwork_path.as_deref() == Some(path) {
                return;
            }
            guard.last_artwork_path = Some(path.to_path_buf());
            let uri: Arc<str> = Arc::from(path_to_file_uri(path));
            if guard.artwork_uri.as_ref() == Some(&uri) {
                return;
            }
            guard.artwork_uri = Some(Arc::clone(&uri));
            guard.rebuild_metadata();
            self.last_artwork_uri = Some(uri);
            guard.cached_metadata.clone()
        };

        if let Err(err) = self
            .server
            .properties_changed([Property::Metadata(meta)])
            .await
        {
            warn!("MPRIS artwork update failed: {err}");
        }
    }

    pub async fn emit_seeked(&self, secs: f64) {
        let pos = Time::from_micros((secs.max(0.0) * 1_000_000.0) as i64);
        if let Err(err) = self.server.emit(Signal::Seeked { position: pos }).await {
            debug!("MPRIS Seeked emit failed: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn test_path_to_file_uri() {
        assert_eq!(
            path_to_file_uri(Path::new("/tmp/cover/art.jpg")),
            "file:///tmp/cover/art.jpg"
        );
        assert_eq!(
            path_to_file_uri(Path::new("/tmp/My Music/100% #1?café.jpg")),
            "file:///tmp/My%20Music/100%25%20%231%3Fcaf%C3%A9.jpg"
        );
    }

    #[test]
    fn test_sanitize_track_id_and_mpris_track() {
        assert_eq!(
            sanitize_track_id("i.abc-123/xyz").as_str(),
            "/org/mpris/MediaPlayer2/Track/i_abc_123_xyz"
        );
        assert_eq!(
            sanitize_track_id("").as_str(),
            "/org/mpris/MediaPlayer2/Track/0"
        );
        let t = Track {
            id: "12345".into(),
            play_id: "i.abc".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            track_number: 3,
            duration_ms: 210_000,
            ..Default::default()
        };
        let mt = MprisTrack::from_track(&t);
        assert_eq!(mt.play_id, "i.abc");
        assert_eq!(mt.track_id.as_str(), "/org/mpris/MediaPlayer2/Track/i_abc");
        let meta = build_metadata(Some(&mt), 210.0, Some("file:///tmp/cover.jpg"));
        assert_eq!(meta.title(), Some("Song"));
    }

    #[test]
    fn test_interpolated_position_secs() {
        let paused = MprisState {
            state: PlaybackState::Paused,
            current_time_secs: 42.5,
            duration_secs: 180.0,
            updated_at: Some(Instant::now() - Duration::from_secs(10)),
            ..Default::default()
        };
        assert!((paused.interpolated_position_secs() - 42.5).abs() < 1e-6);

        let playing = MprisState {
            state: PlaybackState::Playing,
            current_time_secs: 10.0,
            duration_secs: 100.0,
            updated_at: Some(Instant::now() - Duration::from_secs(5)),
            ..Default::default()
        };
        let pos = playing.interpolated_position_secs();
        assert!((14.9..=16.5).contains(&pos), "unexpected pos {pos}");

        let clamped = MprisState {
            state: PlaybackState::Playing,
            current_time_secs: 98.0,
            duration_secs: 100.0,
            updated_at: Some(Instant::now() - Duration::from_secs(20)),
            ..Default::default()
        };
        assert!((clamped.interpolated_position_secs() - 100.0).abs() < 1e-6);
    }
}
