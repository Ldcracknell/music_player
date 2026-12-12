use std::path::Path;
use std::sync::{Arc, RwLock};

use anyhow::{Context, Result};
use mpris_server::zbus::{self, fdo};
use mpris_server::{
    LoopStatus, Metadata, PlaybackRate, PlaybackStatus, Property, RootInterface, Server, Time,
    TrackId, Volume, PlayerInterface,
};
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, warn};

use crate::model::{BackendCommand, PlaybackSnapshot, PlaybackState, RepeatMode};

#[derive(Debug, Clone)]
struct MprisState {
    snapshot: PlaybackSnapshot,
    artwork_uri: Option<String>,
}

impl Default for MprisState {
    fn default() -> Self {
        Self {
            snapshot: PlaybackSnapshot::default(),
            artwork_uri: None,
        }
    }
}

pub struct MprisPlayer {
    state: Arc<RwLock<MprisState>>,
    cmd_tx: UnboundedSender<BackendCommand>,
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

fn playback_status_from_state(state: PlaybackState) -> PlaybackStatus {
    match state {
        PlaybackState::Playing | PlaybackState::Loading | PlaybackState::Waiting | PlaybackState::Seeking | PlaybackState::Stalled => {
            PlaybackStatus::Playing
        }
        PlaybackState::Paused => PlaybackStatus::Paused,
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

fn build_metadata(snapshot: &PlaybackSnapshot, artwork_uri: Option<&str>) -> Metadata {
    let Some(track) = &snapshot.now_playing else {
        return Metadata::builder().trackid(TrackId::NO_TRACK).build();
    };
    let track_id = sanitize_track_id(track.effective_play_id());
    let len_ms = if track.duration_ms > 0 {
        track.duration_ms as i64
    } else {
        (snapshot.duration_secs * 1000.0).max(0.0) as i64
    };

    let mut builder = Metadata::builder()
        .trackid(track_id)
        .title(track.title.clone())
        .artist(vec![track.artist.clone()])
        .album(track.album.clone());

    if len_ms > 0 {
        builder = builder.length(Time::from_millis(len_ms));
    }
    if let Some(uri) = artwork_uri {
        builder = builder.art_url(uri.to_string());
    }
    builder.build()
}

impl RootInterface for MprisPlayer {
    async fn raise(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::RaiseWindow);
        Ok(())
    }

    async fn quit(&self) -> fdo::Result<()> {
        let _ = self.cmd_tx.send(BackendCommand::Shutdown);
        Ok(())
    }

    async fn can_quit(&self) -> fdo::Result<bool> {
        Ok(false)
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
        let cur = self
            .state
            .read()
            .map(|s| s.snapshot.current_time_secs)
            .unwrap_or(0.0);
        let target = (cur + (offset.as_micros() as f64 / 1_000_000.0)).max(0.0);
        let _ = self.cmd_tx.send(BackendCommand::Seek(target));
        Ok(())
    }

    async fn set_position(&self, _track_id: TrackId, position: Time) -> fdo::Result<()> {
        let secs = (position.as_micros() as f64 / 1_000_000.0).max(0.0);
        let _ = self.cmd_tx.send(BackendCommand::Seek(secs));
        Ok(())
    }

    async fn open_uri(&self, _uri: String) -> fdo::Result<()> {
        Ok(())
    }

    async fn playback_status(&self) -> fdo::Result<PlaybackStatus> {
        let state = self
            .state
            .read()
            .map(|s| s.snapshot.state)
            .unwrap_or(PlaybackState::None);
        Ok(playback_status_from_state(state))
    }

    async fn loop_status(&self) -> fdo::Result<LoopStatus> {
        let repeat = self
            .state
            .read()
            .map(|s| s.snapshot.repeat)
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
        let on = self
            .state
            .read()
            .map(|s| s.snapshot.shuffle.is_on())
            .unwrap_or(false);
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
        Ok(build_metadata(&guard.snapshot, guard.artwork_uri.as_deref()))
    }

    async fn volume(&self) -> fdo::Result<Volume> {
        let vol = self
            .state
            .read()
            .map(|s| s.snapshot.volume)
            .unwrap_or(0.75);
        Ok(vol)
    }

    async fn set_volume(&self, volume: Volume) -> zbus::Result<()> {
        let _ = self
            .cmd_tx
            .send(BackendCommand::SetVolume(volume.clamp(0.0, 1.0)));
        Ok(())
    }

    async fn position(&self) -> fdo::Result<Time> {
        let secs = self
            .state
            .read()
            .map(|s| s.snapshot.current_time_secs)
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
        Ok(true)
    }

    async fn can_go_previous(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn can_play(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn can_pause(&self) -> fdo::Result<bool> {
        Ok(true)
    }

    async fn can_seek(&self) -> fdo::Result<bool> {
        Ok(true)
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
}

impl MprisService {
    pub async fn start(cmd_tx: UnboundedSender<BackendCommand>) -> Result<Self> {
        let state = Arc::new(RwLock::new(MprisState::default()));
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
        })
    }

    pub async fn update(&mut self, snapshot: &PlaybackSnapshot, artwork_path: Option<&Path>) {
        let art_uri = artwork_path.map(|p| format!("file://{}", p.display()));
        if let Ok(mut guard) = self.state.write() {
            guard.snapshot = snapshot.clone();
            if art_uri.is_some() || snapshot.now_playing.is_none() {
                guard.artwork_uri = art_uri.clone();
            }
        }

        let effective_art = {
            self.state
                .read()
                .ok()
                .and_then(|s| s.artwork_uri.clone())
        };

        let mut changed = Vec::new();
        let status = playback_status_from_state(snapshot.state);
        if status != self.last_status {
            self.last_status = status;
            changed.push(Property::PlaybackStatus(status));
        }

        let loop_status = loop_status_from_repeat(snapshot.repeat);
        if loop_status != self.last_loop {
            self.last_loop = loop_status;
            changed.push(Property::LoopStatus(loop_status));
        }

        let shuffle = snapshot.shuffle.is_on();
        if shuffle != self.last_shuffle {
            self.last_shuffle = shuffle;
            changed.push(Property::Shuffle(shuffle));
        }

        if (snapshot.volume - self.last_volume).abs() > 0.01 {
            self.last_volume = snapshot.volume;
            changed.push(Property::Volume(snapshot.volume));
        }

        let track_key = snapshot
            .now_playing
            .as_ref()
            .map(|t| t.effective_play_id().to_string());
        if track_key != self.last_track_key || effective_art != self.last_artwork_uri {
            self.last_track_key = track_key;
            self.last_artwork_uri = effective_art.clone();
            changed.push(Property::Metadata(build_metadata(
                snapshot,
                effective_art.as_deref(),
            )));
        }

        if !changed.is_empty()
            && let Err(err) = self.server.properties_changed(changed).await
        {
            warn!("MPRIS properties_changed failed: {err}");
        }
    }
}
