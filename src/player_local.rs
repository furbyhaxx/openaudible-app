#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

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
        let handle = track.file_handle();
        if let Some(path) = handle.path() {
            return Ok(path.to_string_lossy().into_owned());
        }
        cache_saf_track(track, &handle)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn cache_saf_track(track: &LocalTrack, handle: &hobel::FileHandle) -> Result<String, String> {
    use std::fs;
    use std::io;

    const MAX_CACHE_FILES: usize = 8;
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
    if track.modified_ms.is_none_or(|ms| ms == 0)
        || !fs::metadata(&target)
            .is_ok_and(|m| m.is_file() && m.len() != 0 && Some(m.len()) == track.file_size)
    {
        let tmp = cache_dir.join(format!("{}.part", uuid::Uuid::new_v4()));
        let result = (|| -> io::Result<()> {
            let mut out = fs::File::create_new(&tmp)?;
            let copied = io::copy(&mut reader, &mut out)?;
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
