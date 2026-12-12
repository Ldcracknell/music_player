use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use anyhow::{Context, Result};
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

#[derive(Debug, Clone, Default)]
struct MprisState {
    state: PlaybackState,
    stable_playing: bool,
    now_playing: Option<Track>,
    current_time_secs: f64,
    duration_secs: f64,
    volume: f64,
    shuffle: bool,
    repeat: RepeatMode,
    queue_len: usize,
    queue_position: usize,
    updated_at: Option<Instant>,
    artwork_uri: Option<String>,
}

impl MprisState {
    fn interpolated_position_secs(&self) -> f64 {
        let mut pos = self.current_time_secs;
        if self.state.is_playing()
            && let Some(updated_at) = self.updated_at
        {
            pos += updated_at.elapsed().as_secs_f64();
        }
        if self.duration_secs > 0.0 {
            pos.clamp(0.0, self.duration_secs)
        } else {
            pos.max(0.0)
        }
    }

    fn current_track_id(&self) -> TrackId {
        self.now_playing
            .as_ref()
            .map(|t| sanitize_track_id(t.effective_play_id()))
            .unwrap_or(TrackId::NO_TRACK)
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
    let clean: String = raw_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let suffix = if clean.is_empty() { "0" } else { clean.as_str() };
    let path = format!("/org/mpris/MediaPlayer2/Track/{suffix}");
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

fn build_metadata(state: &MprisState) -> Metadata {
    let Some(track) = &state.now_playing else {
        return Metadata::builder().trackid(TrackId::NO_TRACK).build();
    };
    let track_id = sanitize_track_id(track.effective_play_id());
    let len_ms = if track.duration_ms > 0 {
        track.duration_ms as i64
    } else {
        (state.duration_secs * 1000.0).max(0.0) as i64
    };

    let mut builder = Metadata::builder()
        .trackid(track_id)
        .title(track.title.clone())
        .artist(vec![track.artist.clone()])
        .album(track.album.clone());

    if track.track_number > 0 {
        builder = builder.track_number(track.track_number.min(i32::MAX as u32) as i32);
    }
    if len_ms > 0 {
        builder = builder.length(Time::from_millis(len_ms));
    }
    if let Some(uri) = &state.artwork_uri {
        builder = builder.art_url(uri.clone());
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
        Ok(build_metadata(&guard))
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
    last_track_key: Option<String>,
    last_artwork_uri: Option<String>,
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
        let track_key = snapshot
            .now_playing
            .as_ref()
            .map(|t| t.effective_play_id().to_string());
        let track_changed = track_key != self.last_track_key;

        let new_art_uri = if let Some(p) = artwork_path {
            Some(path_to_file_uri(p))
        } else if snapshot.now_playing.is_none() {
            None
        } else if track_changed {
            snapshot
                .now_playing
                .as_ref()
                .and_then(|t| t.artwork_url.as_deref())
                .map(|url| artwork_url_for_size(url, 300))
                .filter(|s| !s.is_empty())
        } else {
            self.last_artwork_uri.clone()
        };

        let mut seek_jump_target: Option<f64> = None;
        let state_snapshot = {
            let Ok(mut guard) = self.state.write() else {
                return;
            };
            if !track_changed && snapshot.now_playing.is_some() {
                let expected = guard.interpolated_position_secs();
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
            guard.state = snapshot.state;
            guard.now_playing = snapshot.now_playing.clone();
            guard.current_time_secs = snapshot.current_time_secs;
            guard.duration_secs = snapshot.duration_secs;
            guard.volume = snapshot.volume;
            guard.shuffle = snapshot.shuffle.is_on();
            guard.repeat = snapshot.repeat;
            guard.queue_len = snapshot.queue.len();
            guard.queue_position = snapshot.queue_position;
            guard.updated_at = Some(Instant::now());
            guard.artwork_uri = new_art_uri;
            guard.clone()
        };

        self.emit_diff(&state_snapshot, track_key).await;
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
        let mut seeked_to: Option<f64> = if explicit_seek {
            Some(current_time_secs)
        } else {
            None
        };
        let state_snapshot = {
            let Ok(mut guard) = self.state.write() else {
                return;
            };
            if !explicit_seek && guard.now_playing.is_some() {
                let expected = guard.interpolated_position_secs();
                if (current_time_secs - expected).abs() > 1.5 {
                    seeked_to = Some(current_time_secs);
                }
            }
            guard.current_time_secs = current_time_secs;
            if duration_secs > 0.0 {
                guard.duration_secs = duration_secs;
            }
            guard.updated_at = Some(Instant::now());
            guard.clone()
        };

        let track_key = state_snapshot
            .now_playing
            .as_ref()
            .map(|t| t.effective_play_id().to_string());
        self.emit_diff(&state_snapshot, track_key).await;
        if let Some(secs) = seeked_to {
            self.emit_seeked(secs).await;
        }
    }

    pub async fn update_volume(&mut self, volume: f64) {
        let vol = volume.clamp(0.0, 1.0);
        if let Ok(mut guard) = self.state.write() {
            guard.volume = vol;
        }
        if (vol - self.last_volume).abs() > 0.001
            || ((vol == 0.0 || vol == 1.0) && self.last_volume != vol)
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
        let state_snapshot = {
            let Ok(mut guard) = self.state.write() else {
                return;
            };
            let matches = guard
                .now_playing
                .as_ref()
                .is_some_and(|t| t.effective_play_id() == track_play_id);
            if !matches {
                return;
            }
            guard.artwork_uri = Some(path_to_file_uri(path));
            guard.clone()
        };

        let track_key = state_snapshot
            .now_playing
            .as_ref()
            .map(|t| t.effective_play_id().to_string());
        self.emit_diff(&state_snapshot, track_key).await;
    }

    pub async fn emit_seeked(&self, secs: f64) {
        let pos = Time::from_micros((secs.max(0.0) * 1_000_000.0) as i64);
        if let Err(err) = self.server.emit(Signal::Seeked { position: pos }).await {
            debug!("MPRIS Seeked emit failed: {err}");
        }
    }

    async fn emit_diff(&mut self, state: &MprisState, track_key: Option<String>) {
        let mut changed = Vec::new();
        let status = effective_playback_status(state.state, state.stable_playing);
        if status != self.last_status {
            self.last_status = status;
            changed.push(Property::PlaybackStatus(status));
        }

        let loop_status = loop_status_from_repeat(state.repeat);
        if loop_status != self.last_loop {
            self.last_loop = loop_status;
            changed.push(Property::LoopStatus(loop_status));
        }

        if state.shuffle != self.last_shuffle {
            self.last_shuffle = state.shuffle;
            changed.push(Property::Shuffle(state.shuffle));
        }

        if (state.volume - self.last_volume).abs() > 0.001
            || ((state.volume == 0.0 || state.volume == 1.0) && self.last_volume != state.volume)
        {
            self.last_volume = state.volume;
            changed.push(Property::Volume(state.volume));
        }

        let caps = state.capabilities();
        if caps.0 != self.last_caps.0 {
            changed.push(Property::CanGoNext(caps.0));
        }
        if caps.1 != self.last_caps.1 {
            changed.push(Property::CanGoPrevious(caps.1));
        }
        if caps.2 != self.last_caps.2 {
            changed.push(Property::CanPlay(caps.2));
        }
        if caps.3 != self.last_caps.3 {
            changed.push(Property::CanPause(caps.3));
        }
        if caps.4 != self.last_caps.4 {
            changed.push(Property::CanSeek(caps.4));
        }
        self.last_caps = caps;

        let duration_ms = state
            .now_playing
            .as_ref()
            .map(|t| {
                if t.duration_ms > 0 {
                    t.duration_ms as i64
                } else {
                    (state.duration_secs * 1000.0).max(0.0) as i64
                }
            })
            .unwrap_or(0);

        if track_key != self.last_track_key
            || state.artwork_uri != self.last_artwork_uri
            || duration_ms != self.last_duration_ms
        {
            self.last_track_key = track_key;
            self.last_artwork_uri = state.artwork_uri.clone();
            self.last_duration_ms = duration_ms;
            changed.push(Property::Metadata(build_metadata(state)));
        }

        if !changed.is_empty()
            && let Err(err) = self.server.properties_changed(changed).await
        {
            warn!("MPRIS properties_changed failed: {err}");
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
