//! Receiver discovery, handoff, remote transport queue, polling, loss recovery, and auth isolation.

use crate::api::sessions::SessionSyncPayload;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use hobel::{AppHandle, TextEdit, Tx};

use super::State;
use super::storage::background;
use crate::api::{AudioTrack, Client};
use crate::model::Book;
use crate::player::RemoteCommand;
use crate::receiver::{
    self, ReceiverDevice, ReceiverError, ReceiverStatus, ReceiverTransportState,
};
use crate::sources::SourceKind;

const MAX_POLL_FAILURES: u32 = 2;
const POLL_INTERVAL_PLAYING_SECS: f64 = 1.5;
const POLL_INTERVAL_PAUSED_SECS: f64 = 4.0;
const SESSION_SYNC_INTERVAL_SECS: f64 = 15.0;

#[derive(Clone, Debug)]
pub struct ActiveReceiver {
    pub device: ReceiverDevice,
    pub source_id: String,
    pub server: String,
    pub username: String,
    pub book_id: String,
    pub session_id: String,
    pub tracks: Vec<AudioTrack>,
    pub track_index: usize,
    pub title: String,
    pub author: String,
    pub duration: f64,
}

#[derive(Clone, Debug)]
enum QueuedCommand {
    Play,
    Pause,
    Seek {
        track_position: f64,
    },
    SwitchTrack {
        track_index: usize,
        track_position: f64,
        playing: bool,
    },
    SetVolume(u8),
    SetMute(bool),
}

pub struct ReceiverState {
    pub discovered: Vec<ReceiverDevice>,
    pub scanning: bool,
    pub discovery_supported: bool,
    pub active: Option<ActiveReceiver>,
    pub connecting: Option<String>,
    pub url_input: TextEdit,
    pub url_error: Option<String>,
    pub url_connecting: bool,
    pub volume: Option<u8>,
    pub muted: bool,
    pub generation: u64,
    pub poll_generation: u64,
    pub next_poll_at: f64,
    pub poll_inflight: bool,
    pub consecutive_failures: u32,
    pub last_sync_at: f64,
    pub pending_seek: Option<f64>,
    command_queue: VecDeque<QueuedCommand>,
    command_inflight: bool,
    pending_updates: Arc<Mutex<VecDeque<ReceiverUpdate>>>,
}

type ReceiverUpdate = Box<dyn FnOnce(&mut State, &mut Tx) -> bool + Send>;

#[derive(Clone)]
struct ReceiverSink {
    handle: Option<AppHandle<State>>,
    queue: Arc<Mutex<VecDeque<ReceiverUpdate>>>,
}

impl ReceiverSink {
    fn dispatch(self, f: impl FnOnce(&mut State, &mut Tx) -> bool + Send + 'static) {
        if let Some(handle) = self.handle {
            handle.update_if(f);
        } else if let Ok(mut q) = self.queue.lock() {
            q.push_back(Box::new(f));
        }
    }
}

impl Default for ReceiverState {
    fn default() -> Self {
        Self {
            discovered: Vec::new(),
            scanning: false,
            discovery_supported: !cfg!(target_arch = "wasm32"),
            active: None,
            connecting: None,
            url_input: TextEdit::new(""),
            url_error: None,
            url_connecting: false,
            volume: None,
            muted: false,
            generation: 0,
            poll_generation: 0,
            next_poll_at: 0.0,
            poll_inflight: false,
            consecutive_failures: 0,
            last_sync_at: 0.0,
            pending_seek: None,
            command_queue: VecDeque::new(),
            command_inflight: false,
            pending_updates: Arc::new(Mutex::new(VecDeque::new())),
        }
    }
}

impl ReceiverState {
    fn reset_active_runtime(&mut self) {
        self.generation += 1;
        self.poll_generation += 1;
        self.active = None;
        self.connecting = None;
        self.volume = None;
        self.muted = false;
        self.poll_inflight = false;
        self.consecutive_failures = 0;
        self.pending_seek = None;
        self.command_queue.clear();
        self.command_inflight = false;
    }

    fn merge_discovered(&mut self, found: Vec<ReceiverDevice>) {
        let mut merged = found;
        for existing in &self.discovered {
            let active_or_manual = existing.manual
                || self
                    .active
                    .as_ref()
                    .is_some_and(|a| a.device.id == existing.id);
            if active_or_manual && !merged.iter().any(|d| d.id == existing.id) {
                merged.push(existing.clone());
            }
        }
        self.discovered = merged;
    }

    fn upsert_device(&mut self, device: ReceiverDevice) {
        if let Some(slot) = self.discovered.iter_mut().find(|d| d.id == device.id) {
            *slot = device;
        } else {
            self.discovered.push(device);
        }
    }
}
impl State {
    fn receiver_sink(&self) -> ReceiverSink {
        ReceiverSink {
            handle: self.handle.clone(),
            queue: self.receiver.pending_updates.clone(),
        }
    }

    /// Checks whether the currently loaded book can be streamed to a network receiver without
    /// leaking credentials. Returns `(display_book, server_client, server_book)`.
    pub fn cast_eligibility(&self) -> Result<(Book, Client, Book), &'static str> {
        let Some(display) = self.player.book() else {
            return Err(crate::t!("receiver.no_book"));
        };
        match display.source_kind {
            SourceKind::Demo => Err(crate::t!("receiver.demo_unsupported")),
            SourceKind::Local => {
                let Some(copy) = self.server_copies.get(&display.id) else {
                    return Err(crate::t!("receiver.local_unsupported"));
                };
                if !self.network_status.online() {
                    return Err(crate::t!("receiver.offline_unsupported"));
                }
                let Some(client) = self.client_for(&copy.source_id) else {
                    return Err(crate::t!("toast.sign_in_to_play"));
                };
                Ok((display.clone(), client, copy.clone()))
            }
            SourceKind::Server => {
                if !self.network_status.online() {
                    return Err(crate::t!("receiver.offline_unsupported"));
                }
                let Some(client) = self.client_for(&display.source_id) else {
                    return Err(crate::t!("toast.sign_in_to_play"));
                };
                Ok((display.clone(), client, display.clone()))
            }
        }
    }

    fn cast_target_for_book(&self, display: &Book) -> Option<(Client, Book)> {
        if !self.network_status.online() {
            return None;
        }
        match display.source_kind {
            SourceKind::Demo => None,
            SourceKind::Local => {
                let copy = self.server_copies.get(&display.id)?;
                let client = self.client_for(&copy.source_id)?;
                Some((client, copy.clone()))
            }
            SourceKind::Server => {
                let client = self.client_for(&display.source_id)?;
                Some((client, display.clone()))
            }
        }
    }

    pub fn refresh_receivers(&mut self) {
        if self.receiver.scanning {
            return;
        }
        let sink = self.receiver_sink();
        self.receiver.scanning = true;
        if !background("receiver-discover", async move {
            let result = receiver::discover().await;
            sink.dispatch(move |state, _| {
                state.receiver.scanning = false;
                state.receiver.discovery_supported = result.supported;
                if result.supported {
                    state.receiver.merge_discovered(result.devices);
                }
                true
            });
        }) {
            self.receiver.scanning = false;
        }
    }

    pub fn connect_receiver_url(&mut self, _tx: &mut Tx) {
        let raw = self.receiver.url_input.text.trim().to_owned();
        if raw.is_empty() {
            self.receiver.url_error = Some(crate::t!("receiver.enter_url").to_owned());
            return;
        }
        if let Err(err) = crate::receiver::sanitize_receiver_url(&raw)
            && !(cfg!(target_arch = "wasm32") && raw.starts_with('/'))
        {
            self.receiver.url_error = Some(err.to_string());
            return;
        }
        let sink = self.receiver_sink();
        self.receiver.url_error = None;
        self.receiver.url_connecting = true;
        if !background("receiver-probe", async move {
            let result = receiver::probe_url(&raw, true).await;
            sink.dispatch(move |state, tx| {
                state.receiver.url_connecting = false;
                match result {
                    Ok(device) => {
                        state.receiver.url_input = TextEdit::new("");
                        state.receiver.url_error = None;
                        state.receiver.upsert_device(device.clone());
                        if state.player.book().is_some() {
                            state.select_receiver(device, tx);
                        } else {
                            state.toast(
                                crate::tf!("receiver.added", "name" => device.friendly_name),
                                tx,
                            );
                        }
                    }
                    Err(err) => {
                        state.receiver.url_error = Some(err.to_string());
                    }
                }
                true
            });
        }) {
            self.receiver.url_connecting = false;
            self.receiver.url_error = Some(crate::t!("receiver.connect_failed").to_owned());
        }
    }

    pub fn select_receiver(&mut self, device: ReceiverDevice, tx: &mut Tx) {
        if self
            .receiver
            .active
            .as_ref()
            .is_some_and(|a| a.device.id == device.id)
            && self.player.is_remote()
        {
            return;
        }
        let (display_book, client, cast_book) = match self.cast_eligibility() {
            Ok(target) => target,
            Err(reason) => {
                self.toast(reason, tx);
                return;
            }
        };
        let handoff_pos = self.player.position();
        let was_playing = self.player.is_playing();
        self.start_receiver_handoff(
            device,
            display_book,
            client,
            cast_book,
            handoff_pos,
            was_playing,
            tx,
        );
    }

    pub(super) fn handoff_book_to_active_receiver(
        &mut self,
        display_book: Book,
        at: Option<f64>,
        tx: &mut Tx,
    ) -> bool {
        let Some(active_device) = self.receiver.active.as_ref().map(|a| a.device.clone()) else {
            return false;
        };
        let Some((client, cast_book)) = self.cast_target_for_book(&display_book) else {
            self.disconnect_receiver(false, tx);
            self.toast(crate::t!("receiver.returned_for_local_book"), tx);
            return false;
        };
        let position = at
            .unwrap_or_else(|| {
                if crate::model::reached_end(display_book.position, display_book.duration) {
                    0.0
                } else {
                    display_book.position
                }
            })
            .clamp(0.0, display_book.duration.max(0.0));
        self.start_receiver_handoff(
            active_device,
            display_book,
            client,
            cast_book,
            position,
            true,
            tx,
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn start_receiver_handoff(
        &mut self,
        device: ReceiverDevice,
        display_book: Book,
        client: Client,
        cast_book: Book,
        handoff_pos: f64,
        was_playing: bool,
        tx: &mut Tx,
    ) {
        let Some(remote_id) = cast_book.remote_id.clone() else {
            return;
        };
        let sink = self.receiver_sink();
        let source_session = self.server_sessions.get(&cast_book.source_id).cloned();
        let (server, username) = source_session
            .map(|s| (s.server, s.username))
            .unwrap_or_default();

        let prev_pos = self.player.position();
        let prev_active = self.receiver.active.take();
        let prev_client = prev_active
            .as_ref()
            .and_then(|old| self.client_for(&old.source_id));
        let sync_prev = self.progress_sync_enabled()
            && prev_active
                .as_ref()
                .is_some_and(|a| self.source_allows_sync(&a.source_id));

        self.receiver.reset_active_runtime();
        let r#gen = self.receiver.generation;
        self.receiver.connecting = Some(device.id.clone());

        let title = cast_book.title.clone();
        let author = cast_book.author.clone();
        let duration = cast_book.duration.max(display_book.duration);
        let cast_source_id = cast_book.source_id.clone();

        if !background("receiver-handoff", async move {
            if let Some(old) = prev_active {
                let _ = receiver::stop(&old.device).await;
                if let Some(old_c) = prev_client {
                    let sync_body = sync_prev.then_some(SessionSyncPayload {
                        current_time: prev_pos,
                        duration: old.duration,
                        time_listened: 0.0,
                    });
                    let _ = old_c
                        .close_play_session(&old.session_id, sync_body.as_ref())
                        .await;
                }
            }

            let mut auth_failed = false;
            let outcome: Result<(_, usize, bool, Option<u8>, bool), String> = async {
                let session = client.start_cast_session(&remote_id).await.map_err(|e| {
                    auth_failed = matches!(e, crate::api::Error::Http(401 | 403));
                    e.to_string()
                })?;
                let track_idx = session
                    .audio_tracks
                    .iter()
                    .rposition(|t| handoff_pos >= t.start_offset)
                    .unwrap_or(0);
                let track = &session.audio_tracks[track_idx];
                let abs_index = track.index.unwrap_or((track_idx + 1) as u32);
                let track_url = client
                    .public_session_track_url(&session.id, abs_index)
                    .map_err(|e| e.to_string())?;
                let rel_pos = (handoff_pos - track.start_offset).max(0.0);
                let load = match receiver::load_and_play(
                    &device,
                    &title,
                    &author,
                    &track_url,
                    &track.mime_type,
                    track.duration,
                    (rel_pos >= 1.0).then_some(rel_pos),
                    was_playing,
                )
                .await
                {
                    Ok(outcome) => outcome,
                    Err(err) => {
                        let _ = client.close_play_session(&session.id, None).await;
                        return Err(err.to_string());
                    }
                };
                let (vol, muted) = if device.rendering_control_url.is_some() {
                    receiver::poll_status(&device, true)
                        .await
                        .map_or((None, false), |s| (s.volume, s.muted.unwrap_or(false)))
                } else {
                    (None, false)
                };
                Ok((session, track_idx, load.seek_pending, vol, muted))
            }
            .await;

            sink.dispatch(move |state, tx| {
                let still_valid = state.receiver.generation == r#gen
                    && state.client_for(&cast_source_id).is_some()
                    && state.player.book().is_some();
                if !still_valid {
                    if let Ok((session, _, _, _, _)) = outcome {
                        let cleanup_device = device.clone();
                        let cleanup_client = client.clone();
                        background("receiver-abort", async move {
                            let _ = receiver::stop(&cleanup_device).await;
                            let _ = cleanup_client.close_play_session(&session.id, None).await;
                        });
                    }
                    return false;
                }
                state.receiver.connecting = None;
                match outcome {
                    Ok((session, track_idx, seek_pending, vol, muted)) => {
                        let tracks = session.audio_tracks.clone();
                        let rel_pos = tracks
                            .get(track_idx)
                            .map_or(0.0, |t| (handoff_pos - t.start_offset).max(0.0));
                        state.player.activate_remote(
                            display_book.clone(),
                            tracks.clone(),
                            handoff_pos,
                            tx.clock(),
                            was_playing,
                        );
                        state.receiver.upsert_device(device.clone());
                        state.receiver.active = Some(ActiveReceiver {
                            device: device.clone(),
                            source_id: cast_source_id,
                            server,
                            username,
                            book_id: display_book.id.clone(),
                            session_id: session.id,
                            tracks,
                            track_index: track_idx,
                            title: display_book.title.clone(),
                            author: display_book.author.clone(),
                            duration,
                        });
                        state.receiver.volume = vol;
                        state.receiver.muted = muted;
                        state.receiver.pending_seek = if seek_pending && rel_pos >= 1.0 {
                            Some(rel_pos)
                        } else {
                            None
                        };
                        state.receiver.next_poll_at = tx.clock() + POLL_INTERVAL_PLAYING_SECS;
                        state.receiver.last_sync_at = tx.clock();
                        state.attach_active_artwork();
                        state.playback_changed(tx);
                        tx.wake_at(state.receiver.next_poll_at);
                        state.toast(
                            crate::tf!("receiver.connected", "name" => device.friendly_name),
                            tx,
                        );
                    }
                    Err(msg) => {
                        if auth_failed {
                            state.credential_errors.insert(cast_source_id);
                        }
                        state.toast(msg, tx);
                    }
                }
                true
            });
        }) {
            self.receiver.connecting = None;
            self.toast(crate::t!("receiver.connect_failed"), tx);
        }
    }

    pub fn disconnect_receiver(&mut self, return_local: bool, tx: &mut Tx) {
        let pos = self.player.position();
        let was_playing = self.player.is_playing();
        let book_id = self.player.book().map(|b| b.id.clone());
        let had_active = self.teardown_active_receiver(pos, true, tx.clock());
        if !had_active {
            return;
        }
        if return_local {
            self.player.return_to_standby(pos);
            self.update_book_position();
            self.sync_progress(tx.clock(), true);
            self.toast(crate::t!("receiver.returned_local"), tx);
            if was_playing && let Some(id) = book_id {
                self.play_checked(&id, Some(pos), tx);
            }
        }
    }

    pub(super) fn handle_receiver_loss(&mut self, err: ReceiverError, tx: &mut Tx) {
        let pos = self.player.position();
        let name = self
            .receiver
            .active
            .as_ref()
            .map(|a| a.device.friendly_name.clone());
        let Some(name) = name else {
            return;
        };
        let _ = err;
        self.teardown_active_receiver(pos, false, tx.clock());
        self.player.return_to_standby(pos);
        self.update_book_position();
        self.sync_progress(tx.clock(), true);
        self.toast(crate::tf!("receiver.lost_returned", "name" => name), tx);
    }

    pub(super) fn teardown_receiver_for_source(&mut self, source_id: &str, now: f64) {
        let active_matches = self.receiver.active.as_ref().is_some_and(|a| {
            a.source_id == source_id
                || self
                    .player
                    .book()
                    .is_some_and(|b| b.id == a.book_id && b.source_id == source_id)
        });
        if active_matches {
            let pos = self.player.position();
            self.teardown_active_receiver(pos, true, now);
            self.player.return_to_standby(pos);
            return;
        }
        if self.receiver.connecting.is_some()
            && self.player.book().is_some_and(|b| {
                b.source_id == source_id
                    || self
                        .server_copies
                        .get(&b.id)
                        .is_some_and(|copy| copy.source_id == source_id)
            })
        {
            self.receiver.generation += 1;
            self.receiver.connecting = None;
        }
    }

    pub(super) fn reset_receiver(&mut self) {
        let pos = self.player.position();
        self.teardown_active_receiver(pos, true, 0.0);
        self.receiver.reset_active_runtime();
    }

    fn teardown_active_receiver(&mut self, pos: f64, stop_remote: bool, _now: f64) -> bool {
        let Some(active) = self.receiver.active.take() else {
            return false;
        };
        let client = self.client_for(&active.source_id);
        let sync_enabled =
            self.progress_sync_enabled() && self.source_allows_sync(&active.source_id);
        self.receiver.reset_active_runtime();
        background("receiver-close", async move {
            if stop_remote {
                let _ = receiver::stop(&active.device).await;
            }
            if let Some(client) = client {
                let sync_body = sync_enabled.then_some(SessionSyncPayload {
                    current_time: pos,
                    duration: active.duration,
                    time_listened: 0.0,
                });
                let _ = client
                    .close_play_session(&active.session_id, sync_body.as_ref())
                    .await;
            }
        });
        true
    }

    pub fn set_receiver_volume(&mut self, volume: u8, tx: &mut Tx) {
        if self.receiver.active.is_none() {
            return;
        }
        let clamped = volume.min(100);
        self.receiver.volume = Some(clamped);
        self.enqueue_receiver_command(QueuedCommand::SetVolume(clamped), tx);
    }

    pub fn toggle_receiver_mute(&mut self, tx: &mut Tx) {
        if self.receiver.active.is_none() {
            return;
        }
        let next = !self.receiver.muted;
        self.receiver.muted = next;
        self.enqueue_receiver_command(QueuedCommand::SetMute(next), tx);
    }

    pub(super) fn flush_remote_commands(&mut self, tx: &mut Tx) {
        let cmds = self.player.take_remote_commands();
        if cmds.is_empty() || self.receiver.active.is_none() {
            return;
        }
        for cmd in cmds {
            let queued = match cmd {
                RemoteCommand::Play => QueuedCommand::Play,
                RemoteCommand::Pause => {
                    self.sync_active_cast_session();
                    QueuedCommand::Pause
                }
                RemoteCommand::Seek { track_position, .. } => {
                    QueuedCommand::Seek { track_position }
                }
                RemoteCommand::SwitchTrack {
                    track_index,
                    track_position,
                    playing,
                    ..
                } => {
                    if let Some(active) = &mut self.receiver.active {
                        active.track_index = track_index;
                    }
                    QueuedCommand::SwitchTrack {
                        track_index,
                        track_position,
                        playing,
                    }
                }
            };
            self.enqueue_receiver_command(queued, tx);
        }
    }

    fn enqueue_receiver_command(&mut self, cmd: QueuedCommand, tx: &mut Tx) {
        self.receiver.poll_generation += 1;
        match &cmd {
            QueuedCommand::Seek { .. } => {
                self.receiver
                    .command_queue
                    .retain(|existing| !matches!(existing, QueuedCommand::Seek { .. }));
            }
            QueuedCommand::SetVolume(_) => {
                self.receiver
                    .command_queue
                    .retain(|existing| !matches!(existing, QueuedCommand::SetVolume(_)));
            }
            _ => {}
        }
        self.receiver.command_queue.push_back(cmd);
        self.pump_receiver_commands(tx);
    }

    fn pump_receiver_commands(&mut self, tx: &mut Tx) {
        if self.receiver.command_inflight {
            return;
        }
        let Some(cmd) = self.receiver.command_queue.pop_front() else {
            return;
        };
        let Some(active) = self.receiver.active.clone() else {
            self.receiver.command_queue.clear();
            return;
        };
        let sink = self.receiver_sink();
        let r#gen = self.receiver.generation;
        let pending_seek = if matches!(cmd, QueuedCommand::Play) {
            self.receiver.pending_seek.take()
        } else {
            None
        };
        let client = self.client_for(&active.source_id);
        self.receiver.command_inflight = true;

        if !background("receiver-cmd", async move {
            let result: Result<Option<f64>, ReceiverError> = match cmd {
                QueuedCommand::Play => match receiver::play(&active.device).await {
                    Ok(()) => {
                        if let Some(pos) = pending_seek
                            && pos >= 1.0
                        {
                            match receiver::seek(&active.device, pos).await {
                                Ok(()) => Ok(None),
                                Err(ReceiverError::SoapFault { .. }) => Ok(Some(pos)),
                                Err(err) => Err(err),
                            }
                        } else {
                            Ok(None)
                        }
                    }
                    Err(err) => Err(err),
                },
                QueuedCommand::Pause => receiver::pause(&active.device).await.map(|()| None),
                QueuedCommand::Seek { track_position, .. } => {
                    match receiver::seek(&active.device, track_position).await {
                        Ok(()) => Ok(None),
                        Err(ReceiverError::SoapFault { .. }) => Ok(Some(track_position)),
                        Err(err) => Err(err),
                    }
                }
                QueuedCommand::SwitchTrack {
                    track_index,
                    track_position,
                    playing,
                } => match (active.tracks.get(track_index), client) {
                    (Some(track), Some(client)) => {
                        let abs_idx = track.index.unwrap_or((track_index + 1) as u32);
                        match client.public_session_track_url(&active.session_id, abs_idx) {
                            Ok(url) => match receiver::load_and_play(
                                &active.device,
                                &active.title,
                                &active.author,
                                &url,
                                &track.mime_type,
                                track.duration,
                                (track_position >= 1.0).then_some(track_position),
                                playing,
                            )
                            .await
                            {
                                Ok(outcome) => Ok((outcome.seek_pending && track_position >= 1.0)
                                    .then_some(track_position)),
                                Err(err) => Err(err),
                            },
                            Err(err) => Err(ReceiverError::Unsupported(err.to_string())),
                        }
                    }
                    _ => Err(ReceiverError::Unsupported(
                        "Missing receiver track or server session.".into(),
                    )),
                },
                QueuedCommand::SetVolume(vol) => receiver::set_volume(&active.device, vol)
                    .await
                    .map(|()| None),
                QueuedCommand::SetMute(muted) => receiver::set_mute(&active.device, muted)
                    .await
                    .map(|()| None),
            };

            sink.dispatch(move |state, tx| {
                if state.receiver.generation != r#gen || state.receiver.active.is_none() {
                    return false;
                }
                state.receiver.command_inflight = false;
                match result {
                    Ok(seek_deferred) => {
                        state.receiver.consecutive_failures = 0;
                        if let Some(pos) = seek_deferred {
                            state.receiver.pending_seek = Some(pos);
                        }
                        state.pump_receiver_commands(tx);
                    }
                    Err(err) if err.is_connection_loss() => {
                        state.handle_receiver_loss(err, tx);
                    }
                    Err(err) => {
                        state.toast(err.to_string(), tx);
                        state.pump_receiver_commands(tx);
                    }
                }
                true
            });
        }) {
            self.receiver.command_inflight = false;
            self.toast(crate::t!("receiver.control_failed"), tx);
        }
    }

    pub(super) fn poll_receiver(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        let updates: Vec<_> = self
            .receiver
            .pending_updates
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();
        for update in updates {
            if update(self, tx) {
                changed = true;
            }
        }

        let Some(active) = self.receiver.active.clone() else {
            return changed;
        };
        if !self.network_status.online() {
            self.handle_receiver_loss(
                ReceiverError::Network("Network connection lost.".into()),
                tx,
            );
            return true;
        }
        if self.receiver.poll_inflight || now < self.receiver.next_poll_at {
            tx.wake_at(self.receiver.next_poll_at);
            return changed;
        }
        let sink = self.receiver_sink();
        let r#gen = self.receiver.generation;
        let poll_gen = self.receiver.poll_generation;
        let read_volume =
            self.player_panel == super::PlayerPanel::AudioOutput || self.receiver.volume.is_none();
        self.receiver.poll_inflight = true;

        if !background("receiver-poll", async move {
            let res = receiver::poll_status(&active.device, read_volume).await;
            sink.dispatch(move |state, tx| {
                if state.receiver.generation != r#gen || state.receiver.active.is_none() {
                    return false;
                }
                state.receiver.poll_inflight = false;
                let interval = if state.player.is_playing() {
                    POLL_INTERVAL_PLAYING_SECS
                } else {
                    POLL_INTERVAL_PAUSED_SECS
                };
                state.receiver.next_poll_at = tx.clock() + interval;
                tx.wake_at(state.receiver.next_poll_at);

                match res {
                    Ok(status) => {
                        state.apply_receiver_poll_result(poll_gen, status, tx);
                    }
                    Err(err) if err.is_connection_loss() => {
                        state.receiver.consecutive_failures += 1;
                        if state.receiver.consecutive_failures >= MAX_POLL_FAILURES {
                            state.handle_receiver_loss(err, tx);
                        }
                    }
                    Err(_) => {}
                }
                true
            });
        }) {
            self.receiver.poll_inflight = false;
        }
        changed
    }

    fn apply_receiver_poll_result(&mut self, poll_gen: u64, status: ReceiverStatus, tx: &mut Tx) {
        self.receiver.consecutive_failures = 0;
        if let Some(vol) = status.volume {
            self.receiver.volume = Some(vol);
        }
        if let Some(muted) = status.muted {
            self.receiver.muted = muted;
        }
        if self.receiver.poll_generation != poll_gen {
            return;
        }
        let Some(active) = self.receiver.active.clone() else {
            return;
        };
        let was_playing = self.player.is_playing();
        let current_track_dur = active
            .tracks
            .get(active.track_index)
            .map_or(0.0, |t| t.duration);
        let current_track_offset = active
            .tracks
            .get(active.track_index)
            .map_or(0.0, |t| t.start_offset);
        let local_track_pos = (self.player.position() - current_track_offset).max(0.0);

        match status.transport {
            ReceiverTransportState::Playing => {
                if let Some(pending) = self.receiver.pending_seek.take() {
                    self.enqueue_receiver_command(
                        QueuedCommand::Seek {
                            track_position: pending,
                        },
                        tx,
                    );
                } else {
                    self.player.apply_remote_poll(
                        active.track_index,
                        status.position,
                        Some(true),
                        tx.clock(),
                    );
                }
            }
            ReceiverTransportState::Paused => {
                self.player.apply_remote_poll(
                    active.track_index,
                    status.position,
                    Some(false),
                    tx.clock(),
                );
            }
            ReceiverTransportState::Stopped | ReceiverTransportState::NoMedia => {
                let near_track_end = current_track_dur <= 0.0
                    || local_track_pos + 3.0 >= current_track_dur
                    || status.position + 3.0 >= current_track_dur;
                if was_playing && near_track_end {
                    self.advance_remote_track_or_finish(tx);
                } else if was_playing {
                    self.player.apply_remote_poll(
                        active.track_index,
                        status.position,
                        Some(false),
                        tx.clock(),
                    );
                }
            }
            ReceiverTransportState::Transitioning | ReceiverTransportState::Unknown => {}
        }

        if self.player.is_playing()
            && self.progress_sync_enabled()
            && tx.clock() - self.receiver.last_sync_at >= SESSION_SYNC_INTERVAL_SECS
        {
            self.receiver.last_sync_at = tx.clock();
            self.sync_active_cast_session();
        }
    }

    fn advance_remote_track_or_finish(&mut self, tx: &mut Tx) {
        let now = tx.clock();
        if let Some(next_track) = self.player.remote_track_ended(now) {
            if let Some(active) = &mut self.receiver.active {
                active.track_index = next_track;
            }
            self.enqueue_receiver_command(
                QueuedCommand::SwitchTrack {
                    track_index: next_track,
                    track_position: 0.0,
                    playing: true,
                },
                tx,
            );
            return;
        }
        // Final track finished on receiver.
        self.update_book_position();
        self.sync_progress(now, true);
        self.sync_active_cast_session();
        if let Some(next_id) = self.queue.first().cloned()
            && self.book(&next_id).is_some()
        {
            self.play_queued(&next_id, true, tx);
        }
    }

    fn sync_active_cast_session(&self) {
        if !self.progress_sync_enabled() {
            return;
        }
        let Some(active) = self.receiver.active.clone() else {
            return;
        };
        if !self.source_allows_sync(&active.source_id) {
            return;
        }
        let Some(client) = self.client_for(&active.source_id) else {
            return;
        };
        let sink = self.receiver_sink();
        let pos = self.player.position();
        let r#gen = self.receiver.generation;
        let source_id = active.source_id.clone();
        background("receiver-sync", async move {
            let res = client
                .sync_play_session(
                    &active.session_id,
                    &SessionSyncPayload {
                        current_time: pos,
                        duration: active.duration,
                        time_listened: 0.0,
                    },
                )
                .await;
            if let Err(crate::api::Error::Http(401 | 403)) = res {
                sink.dispatch(move |state, tx| {
                    if state.receiver.generation != r#gen {
                        return false;
                    }
                    state.credential_errors.insert(source_id);
                    state.disconnect_receiver(true, tx);
                    state.toast(crate::t!("toast.sign_in_reconnect"), tx);
                    true
                });
            }
        });
    }
}
