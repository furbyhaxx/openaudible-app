#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{
    Arc, Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};

use crate::local::LocalTrack;

pub fn local_track_at(tracks: &[LocalTrack], position: f64) -> usize {
    tracks
        .iter()
        .rposition(|track| position >= track.start_offset)
        .unwrap_or(0)
}

/// Resolves a local track to a filesystem path, copying Android SAF handles into a bounded cache.
/// Blocking I/O for provider-backed handles; run on a worker thread before starting playback.
pub fn resolve_local_track_path(track: &LocalTrack) -> Result<String, String> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = track;
        Err("Local audio playback is not available in the browser.".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        resolve_local_track_path_cancellable(track, None)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve_local_track_path_cancellable(
    track: &LocalTrack,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err("cancelled".into());
    }
    let handle = track.file_handle();
    if let Some(path) = handle.path() {
        let meta = std::fs::metadata(path)
            .map_err(|e| format!("Could not open audio file {}: {e}", path.display()))?;
        if !meta.is_file() {
            return Err(format!("Audio path is not a file: {}", path.display()));
        }
        std::fs::File::open(path)
            .map_err(|e| format!("Could not open audio file {}: {e}", path.display()))?;
        return Ok(path.to_string_lossy().into_owned());
    }
    cache_saf_track(track, &handle, cancel)
}

#[cfg(not(target_arch = "wasm32"))]
fn cache_saf_track(
    track: &LocalTrack,
    handle: &hobel::FileHandle,
    cancel: Option<&AtomicBool>,
) -> Result<String, String> {
    use std::fs;
    use std::io::{self, Read, Write};

    const MAX_CACHE_FILES: usize = 8;
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err("cancelled".into());
    }
    let cache_dir = hobel::dirs::AppDirs::new(crate::sources::STORAGE_APP_ID)
        .map(|dirs| dirs.cache().join("saf-audio"))
        .ok_or_else(|| "Could not determine cache directory for Android audio.".to_string())?;
    fs::create_dir_all(&cache_dir).map_err(|e| format!("Could not create audio cache: {e}"))?;
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut identity = DefaultHasher::new();
    handle.uri().or(track.uri.as_deref()).hash(&mut identity);
    track.path.hash(&mut identity);
    track.modified_ms.hash(&mut identity);
    track.file_size.hash(&mut identity);
    let hash = identity.finish();
    let track_path = PathBuf::from(&track.path);
    let ext = track_path
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 8 && e.bytes().all(|b| b.is_ascii_alphanumeric()))
        .unwrap_or("audio");
    let target = cache_dir.join(format!("{hash:016x}.{ext}"));
    let mut reader = handle
        .reader()
        .map_err(|e| format!("Could not read audio document: {e}"))?;
    if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
        return Err("cancelled".into());
    }
    if track.modified_ms.is_none_or(|ms| ms == 0)
        || !fs::metadata(&target)
            .is_ok_and(|m| m.is_file() && m.len() != 0 && Some(m.len()) == track.file_size)
    {
        let tmp = cache_dir.join(format!("{}.part", uuid::Uuid::new_v4()));
        let result = (|| -> io::Result<()> {
            let mut out = fs::File::create_new(&tmp)?;
            let mut buf = [0u8; 64 * 1024];
            let mut copied = 0_u64;
            loop {
                if cancel.is_some_and(|c| c.load(Ordering::Acquire)) {
                    return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                copied += n as u64;
            }
            if copied == 0
                || track
                    .file_size
                    .is_some_and(|size| size != 0 && size != copied)
            {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete audio document",
                ));
            }
            out.sync_all()?;
            fs::rename(&tmp, &target)
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(tmp);
            if cancel.is_some_and(|c| c.load(Ordering::Acquire))
                || error.kind() == io::ErrorKind::Interrupted
            {
                return Err("cancelled".into());
            }
            return Err(format!("Could not cache audio document: {error}"));
        }
        prune_saf_cache(&cache_dir, MAX_CACHE_FILES, &target);
    }
    Ok(target.to_string_lossy().into_owned())
}

#[cfg(not(target_arch = "wasm32"))]
fn prune_saf_cache(dir: &std::path::Path, max_files: usize, keep: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.path() != keep && e.path().extension().is_none_or(|ext| ext != "part"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            meta.is_file().then(|| (meta.modified().ok(), e.path()))
        })
        .collect();
    if files.len() < max_files {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len().saturating_sub(max_files - 1);
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub(super) struct PrefetchTask {
    pub book_id: String,
    pub track_index: usize,
    pub cancel: Arc<AtomicBool>,
    pub done: Arc<(Mutex<Option<Result<String, String>>>, Condvar)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PrefetchTask {
    pub fn spawn(book_id: String, track_index: usize, track: LocalTrack) -> Option<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new((Mutex::new(None), Condvar::new()));
        let task_cancel = cancel.clone();
        let task_done = done.clone();
        hobel::task::spawn("openaudible-prefetch-track", move || {
            let res = resolve_local_track_path_cancellable(&track, Some(&task_cancel));
            let (lock, cvar) = &*task_done;
            *lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(res);
            cvar.notify_all();
        })
        .ok()?;
        Some(Self {
            book_id,
            track_index,
            cancel,
            done,
        })
    }

    pub fn try_ready_path(&self) -> Option<String> {
        let (lock, _) = &*self.done;
        let guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = guard.as_ref()?.as_ref().ok()?;
        std::fs::File::open(path).ok()?;
        Some(path.clone())
    }

    pub fn has_finished_error(&self) -> bool {
        let (lock, _) = &*self.done;
        lock.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(Result::is_err)
    }

    pub fn wait_or_cancel(&self, cancel: &AtomicBool) -> Option<Result<String, String>> {
        let (lock, cvar) = &*self.done;
        let mut guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while guard.is_none() {
            if cancel.load(Ordering::Acquire) {
                self.cancel.store(true, Ordering::Release);
                return Some(Err("cancelled".into()));
            }
            let (next, _) = cvar
                .wait_timeout(guard, std::time::Duration::from_millis(25))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard = next;
        }
        guard.clone()
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct TransitionResult {
    pub seq: u64,
    pub outcome: Result<String, String>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) struct PendingTransition {
    pub seq: u64,
    pub target_track: usize,
    pub target_position: f64,
    pub want_play: bool,
    pub cancel: Arc<AtomicBool>,
    pub slot: Arc<Mutex<Option<TransitionResult>>>,
    pub joined_prefetch: Option<PrefetchTask>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn spawn_local_transition(
    seq: u64,
    track_index: usize,
    target_position: f64,
    want_play: bool,
    track: LocalTrack,
    joined_prefetch: Option<PrefetchTask>,
    wake: Option<hobel::Waker>,
) -> Result<PendingTransition, String> {
    let cancel = Arc::new(AtomicBool::new(false));
    let slot = Arc::new(Mutex::new(None));
    let worker_cancel = cancel.clone();
    let worker_slot = slot.clone();
    let worker_prefetch = joined_prefetch.clone();
    hobel::task::spawn("openaudible-open-track", move || {
        let outcome = if let Some(prefetch) = worker_prefetch {
            match prefetch.wait_or_cancel(&worker_cancel) {
                Some(Ok(path)) if std::fs::File::open(&path).is_ok() => Ok(path),
                Some(Err(err)) if err == "cancelled" => Err(err),
                _ => resolve_local_track_path_cancellable(&track, Some(&worker_cancel)),
            }
        } else {
            resolve_local_track_path_cancellable(&track, Some(&worker_cancel))
        };
        *worker_slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some(TransitionResult { seq, outcome });
        if let Some(wake) = wake {
            wake();
        }
    })
    .map_err(|e| format!("Could not start local track loader: {e}"))?;
    Ok(PendingTransition {
        seq,
        target_track: track_index,
        target_position,
        want_play,
        cancel,
        slot,
        joined_prefetch,
    })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::model::demo_books;
    use crate::player::PlaybackController;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "oa-pl-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write_wav(&self, name: &str, seconds: f64) -> String {
            let sample_rate: u32 = 8_000;
            let samples = (f64::from(sample_rate) * seconds).round() as u32;
            let data_bytes = samples * 2;
            let mut out = Vec::with_capacity(44 + data_bytes as usize);
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
            out.extend_from_slice(b"WAVEfmt ");
            out.extend_from_slice(&16_u32.to_le_bytes());
            out.extend_from_slice(&1_u16.to_le_bytes());
            out.extend_from_slice(&1_u16.to_le_bytes());
            out.extend_from_slice(&sample_rate.to_le_bytes());
            out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
            out.extend_from_slice(&2_u16.to_le_bytes());
            out.extend_from_slice(&16_u16.to_le_bytes());
            out.extend_from_slice(b"data");
            out.extend_from_slice(&data_bytes.to_le_bytes());
            out.resize(44 + data_bytes as usize, 0);
            let file = self.0.join(name);
            std::fs::write(&file, out).unwrap();
            file.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn two_track_controller(f0: String, f1: String) -> PlaybackController {
        let mut ctrl = PlaybackController::default();
        let mut book = demo_books().remove(0);
        book.duration = 12.0;
        book.chapters.clear();
        book.chapter_count = 0;
        let tracks = vec![
            LocalTrack::from_persisted(
                f0.clone(),
                None,
                "T1".into(),
                0.0,
                6.0,
                None,
                None,
                Some(true),
            ),
            LocalTrack::from_persisted(f1, None, "T2".into(), 6.0, 6.0, None, None, Some(true)),
        ];
        ctrl.play_local_book(book, tracks, f0, 0, Some(3.0), 1.0)
            .unwrap();
        ctrl
    }

    #[test]
    fn resolve_local_track_path_rejects_missing_and_cancelled() {
        let dir = TempDir::new("missing");
        let missing = dir.0.join("gone.wav");
        let track = LocalTrack::from_persisted(
            missing.to_string_lossy().into_owned(),
            None,
            "Missing".into(),
            0.0,
            5.0,
            None,
            None,
            Some(true),
        );
        assert!(resolve_local_track_path_cancellable(&track, None).is_err());

        let existing = dir.write_wav("ok.wav", 1.0);
        let ok_track = LocalTrack::from_persisted(
            existing,
            None,
            "Ok".into(),
            0.0,
            1.0,
            None,
            None,
            Some(true),
        );
        let cancel = AtomicBool::new(true);
        assert_eq!(
            resolve_local_track_path_cancellable(&ok_track, Some(&cancel)).unwrap_err(),
            "cancelled"
        );
    }

    #[test]
    fn pause_during_pending_transition_prevents_restart_and_commits_on_swap() {
        let dir = TempDir::new("pause-pending");
        let f0 = dir.write_wav("01.wav", 6.0);
        let f1 = dir.write_wav("02.wav", 6.0);
        let mut ctrl = two_track_controller(f0, f1.clone());

        ctrl.transition_seq = ctrl.transition_seq.wrapping_add(1);
        let seq = ctrl.transition_seq;
        let slot = Arc::new(Mutex::new(None));
        ctrl.pending_transition = Some(PendingTransition {
            seq,
            target_track: 1,
            target_position: 8.5,
            want_play: true,
            cancel: Arc::new(AtomicBool::new(false)),
            slot: slot.clone(),
            joined_prefetch: None,
        });

        assert!(ctrl.is_transitioning());
        assert_eq!(ctrl.position(), 3.0);

        ctrl.pause();
        assert!(!ctrl.is_playing());
        assert_eq!(ctrl.position(), 3.0);
        assert!(
            !ctrl.pending_transition.as_ref().unwrap().want_play,
            "pause must clear want_play on pending transition"
        );

        *slot.lock().unwrap() = Some(TransitionResult {
            seq,
            outcome: Ok(f1),
        });
        let tick = ctrl.poll_tick(2.0);
        assert!(tick.status);
        assert!(!ctrl.is_transitioning());
        assert_eq!(ctrl.track_index(), Some(1));
        assert_eq!(ctrl.position(), 8.5);
        assert!(!ctrl.is_playing(), "audio must stay paused after swap");
        assert!(ctrl.error.is_none());
    }

    #[test]
    fn stale_transition_completion_is_discarded_after_seek() {
        let dir = TempDir::new("stale-seq");
        let f0 = dir.write_wav("01.wav", 6.0);
        let f1 = dir.write_wav("02.wav", 6.0);
        let mut ctrl = two_track_controller(f0, f1.clone());

        ctrl.transition_seq = ctrl.transition_seq.wrapping_add(1);
        let old_seq = ctrl.transition_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        let slot = Arc::new(Mutex::new(None));
        ctrl.pending_transition = Some(PendingTransition {
            seq: old_seq,
            target_track: 1,
            target_position: 9.0,
            want_play: true,
            cancel: cancel.clone(),
            slot: slot.clone(),
            joined_prefetch: None,
        });

        // Seeking back within track 0 cancels the pending transition.
        ctrl.seek(1.5);
        assert!(cancel.load(Ordering::Acquire));
        assert!(!ctrl.is_transitioning());
        assert_eq!(ctrl.track_index(), Some(0));
        assert_eq!(ctrl.position(), 1.5);

        // Stale worker completion arrives afterwards and must be ignored.
        *slot.lock().unwrap() = Some(TransitionResult {
            seq: old_seq,
            outcome: Ok(f1),
        });
        ctrl.poll_tick(2.0);
        assert_eq!(ctrl.track_index(), Some(0));
        assert_eq!(ctrl.position(), 1.5);
    }

    #[test]
    fn failed_transition_pauses_once_keeps_position_and_retries_cleanly() {
        let dir = TempDir::new("fail-retry");
        let f0 = dir.write_wav("01.wav", 6.0);
        let f1 = dir.0.join("02.wav").to_string_lossy().into_owned();
        let mut ctrl = two_track_controller(f0, f1);

        ctrl.seek(7.5);
        assert!(!ctrl.is_playing());
        assert!(ctrl.error.is_some());
        assert_eq!(ctrl.position(), 3.0);
        assert_eq!(ctrl.retry_position(), 7.5);
        assert!(ctrl.take_failed_local().is_some());

        // Further polling stays paused with no repeated transition loop.
        ctrl.poll_tick(3.0);
        assert!(!ctrl.is_playing());
        assert_eq!(ctrl.position(), 3.0);
        assert!(ctrl.take_failed_local().is_none());

        // Restoring the missing file allows retry to resume at the failed target.
        dir.write_wav("02.wav", 6.0);
        ctrl.retry(4.0);
        assert!(ctrl.error.is_none());
        assert!(ctrl.is_playing());
        assert_eq!(ctrl.track_index(), Some(1));
        assert_eq!(ctrl.position(), 7.5);
    }
}
