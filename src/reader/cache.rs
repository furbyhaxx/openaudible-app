#![forbid(unsafe_code)]

//! Bounded on-disk cache for fetched server ebooks on native platforms.

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const EBOOK_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;
const EBOOK_CACHE_MAX_FILES: usize = 32;

fn cache_dir() -> Option<PathBuf> {
    let dirs = hobel::dirs::AppDirs::new(crate::library_db::APP_ID)?;
    Some(dirs.cache().join("ebooks"))
}

fn cache_filename(book_id: &str, revision: &str) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in book_id.bytes().chain([0]).chain(revision.bytes()) {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("eb-{hash:016x}.bin")
}

fn source_tag(book_id: &str) -> String {
    let source = book_id.split_once(':').map_or("", |(src, _)| src);
    let hash = source.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:08x}-")
}

fn cache_path(book_id: &str, revision: &str) -> Option<PathBuf> {
    let dir = cache_dir()?;
    let prefix = source_tag(book_id);
    Some(dir.join(format!("{prefix}{}", cache_filename(book_id, revision))))
}

pub fn read_cached_ebook(book_id: &str, revision: &str, limit: usize) -> Option<Vec<u8>> {
    let path = cache_path(book_id, revision)?;
    let meta = fs::metadata(&path).ok()?;
    if meta.len() > limit as u64 {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

pub fn write_cached_ebook(book_id: &str, revision: &str, bytes: &[u8]) {
    if bytes.is_empty() || bytes.len() as u64 > EBOOK_CACHE_MAX_BYTES {
        return;
    }
    let Some(path) = cache_path(book_id, revision) else {
        return;
    };
    let Some(dir) = path.parent() else {
        return;
    };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = dir.join(format!(".tmp-{}", uuid::Uuid::new_v4()));
    if fs::write(&tmp, bytes).is_ok() {
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        } else {
            enforce_cache_budget(dir);
        }
    }
}

pub fn remove_source_ebooks(source_id: &str) {
    let Some(dir) = cache_dir() else {
        return;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let prefix = source_tag(&format!("{source_id}:"));
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(&prefix) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn clear_ebook_cache() {
    let Some(dir) = cache_dir() else {
        return;
    };
    let _ = fs::remove_dir_all(&dir);
}

fn enforce_cache_budget(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, u128)> = Vec::new();
    let mut total_bytes: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        let len = meta.len();
        total_bytes = total_bytes.saturating_add(len);
        files.push((path, len, mtime));
    }
    if files.len() <= EBOOK_CACHE_MAX_FILES && total_bytes <= EBOOK_CACHE_MAX_BYTES {
        return;
    }
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut count = files.len();
    for (path, len, _) in files {
        if count <= EBOOK_CACHE_MAX_FILES && total_bytes <= EBOOK_CACHE_MAX_BYTES {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
    let _ = SystemTime::now();
}
