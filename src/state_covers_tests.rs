use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use super::{COVER_SIDE, MAX_COVERS, State};
use crate::api::Account;
use crate::local::{GroupingMode, LocalSourceConfig, scan_directory};
use crate::model::{AuthSession, Library, demo_books};
use crate::sources::{ServerSourceConfig, SourceKind};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "oa-cover-test-{tag}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        let full = self.0.join(rel);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn png_rgba(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..(width * height) {
        pixels.extend_from_slice(&rgba);
    }
    hobel::FramePixels {
        width,
        height,
        scale: 1.0,
        rgba: pixels.into(),
    }
    .to_png()
    .unwrap()
}

fn png(width: u32, height: u32) -> Vec<u8> {
    png_rgba(width, height, [255, 255, 255, 255])
}

fn wav_bytes(seconds: f64) -> Vec<u8> {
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
    out
}

fn drain_ui(
    state: &mut State,
    rx: &mpsc::Receiver<Box<dyn FnOnce(&mut State, &mut hobel::Tx) + Send>>,
) {
    let cb = rx
        .recv_timeout(Duration::from_secs(5))
        .expect("background cover callback");
    let mut tx = hobel::Tx::default();
    cb(state, &mut tx);
    while let Ok(more) = rx.try_recv() {
        more(state, &mut tx);
    }
}

fn first_rgba(state: &State, id: &str) -> [u8; 4] {
    let (_, _, rgba) = state.cover(id).unwrap().to_rgba().unwrap();
    [rgba[0], rgba[1], rgba[2], rgba[3]]
}

#[test]
fn large_artwork_decodes_as_a_thumbnail_with_a_bounded_source() {
    let mut state = State::default();
    state.store_cover("album".into(), png(2400, 2400));
    assert_eq!(state.covers[0].1.wait(), Ok([COVER_SIDE; 2]));
    assert_eq!(
        state.cover("album").unwrap().size(),
        (COVER_SIDE, COVER_SIDE)
    );

    state.store_cover("oversized".into(), png(8192, 1));
    assert!(state.covers[1].1.wait().is_err());
}

#[test]
fn visible_artwork_survives_eviction_until_the_next_frame() {
    let mut state = State::default();
    let bytes = png(8, 8);
    for i in 0..MAX_COVERS {
        state.store_cover(i.to_string(), bytes.clone());
    }
    state.begin_cover_frame();
    assert!(state.cover("0").is_some());
    state.store_cover("new".into(), bytes.clone());
    assert!(state.cover("0").is_some());
    assert!(!state.has_loaded_cover("1"));

    state.begin_cover_frame();
    state.store_cover("next".into(), bytes);
    assert!(!state.has_loaded_cover("0"));
}

#[test]
fn reconnect_clears_server_missing_covers_and_restores_active_artwork_and_title() {
    use crate::model::demo_books;
    use crate::sources::SourceKind;

    let mut state = State::default();
    state.covers_missing.insert("srv-1:book1".into());
    state.covers_missing.insert("local-1".into());
    state.clear_missing_server_covers(Some("srv-1"));
    assert!(!state.covers_missing.contains("srv-1:book1"));
    assert!(state.covers_missing.contains("local-1"));
    let mut active = demo_books().remove(0);
    active.id = "srv-1:twin".into();
    active.source_id = "srv-1".into();
    active.source_kind = SourceKind::Server;
    active.title = "Old Title".into();
    state.player.load_demo(active.clone(), 0.0, false);
    assert_eq!(state.player.missing_artwork(), Some("srv-1:twin"));

    // Merged twin cover stored under local id attaches to active server twin.
    state
        .server_copies
        .insert("local-twin".into(), active.clone());
    state.store_cover("local-twin".into(), png(8, 8));
    assert_eq!(state.player.missing_artwork(), None);

    // Refreshing source catalog updates active book title.
    let mut updated = active;
    updated.title = "Refreshed Title".into();
    state.source_books.insert("srv-1".into(), vec![updated]);
    state.sync_active_player_metadata(Some("srv-1"));
    assert_eq!(state.player.book().unwrap().title, "Refreshed Title");
}

#[test]
fn store_cover_replaces_stale_bytes_and_thumbnail() {
    let mut state = State::default();
    let red = png_rgba(8, 8, [220, 30, 30, 255]);
    let green = png_rgba(8, 8, [30, 210, 40, 255]);
    state.store_cover("album".into(), red);
    assert_eq!(state.covers[0].1.wait(), Ok([8, 8]));
    assert_eq!(first_rgba(&state, "album"), [220, 30, 30, 255]);

    state.store_cover("album".into(), green.clone());
    assert_eq!(state.covers.len(), 1);
    assert_eq!(state.covers[0].1.wait(), Ok([8, 8]));
    assert_eq!(state.covers[0].2.as_ref(), green.as_slice());
    assert_eq!(first_rgba(&state, "album"), [30, 210, 40, 255]);
}

#[test]
fn local_cover_replacement_invalidates_ram_and_disk_caches_without_touching_audio() {
    let lib = TempDir::new("local-lib");
    let cache = TempDir::new("local-cache");
    let red = png_rgba(16, 16, [200, 20, 20, 255]);
    let green = png_rgba(24, 24, [20, 190, 60, 255]);
    lib.write("Book/01.wav", &wav_bytes(2.0));
    lib.write("Book/cover.jpg", &red);

    let cfg = LocalSourceConfig {
        id: "local-1".into(),
        name: "Local".into(),
        path: lib.0.to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    };
    let first_scan = scan_directory(&cfg).unwrap();
    let book_id = first_scan[0].id.clone();

    let (tx, rx) = mpsc::channel();
    let mut state = State::default();
    state.cover_cache_dir = Some(cache.0.clone());
    state.storage.test_ui = Some(tx.clone());
    state.install_local_source(cfg.clone(), first_scan, None);
    state.queue_cover_loads();
    drain_ui(&mut state, &rx);
    assert_eq!(state.covers[0].1.wait(), Ok([16, 16]));
    assert_eq!(first_rgba(&state, &book_id), [200, 20, 20, 255]);

    // Replace art under the unchanged filename without touching audio.
    lib.write("Book/cover.jpg", &green);
    let second_scan = scan_directory(&cfg).unwrap();
    state.apply_local_scan("local-1", second_scan.clone());
    assert!(state.covers_stale.contains(&book_id));
    state.queue_cover_loads();
    drain_ui(&mut state, &rx);
    assert!(!state.covers_stale.contains(&book_id));
    assert_eq!(state.covers[0].1.wait(), Ok([24, 24]));
    assert_eq!(first_rgba(&state, &book_id), [20, 190, 60, 255]);

    // Restart with persisted disk cache and rescan: updated cover survives.
    let (tx2, rx2) = mpsc::channel();
    let mut restarted = State::default();
    restarted.cover_cache_dir = Some(cache.0.clone());
    restarted.storage.test_ui = Some(tx2);
    restarted.install_local_source(cfg, second_scan, None);
    restarted.queue_cover_loads();
    drain_ui(&mut restarted, &rx2);
    assert_eq!(restarted.covers[0].1.wait(), Ok([24, 24]));
    assert_eq!(first_rgba(&restarted, &book_id), [20, 190, 60, 255]);
}

#[test]
fn server_cover_transient_failure_retries_and_updated_remote_art_replaces_stale_cache() {
    let cache = TempDir::new("srv-cache");
    let red = png_rgba(12, 12, [210, 40, 40, 255]);
    let green = png_rgba(14, 14, [40, 200, 50, 255]);
    let blue = png_rgba(16, 16, [40, 80, 230, 255]);
    let responses: Arc<Mutex<Vec<(&'static str, Vec<u8>)>>> = Arc::new(Mutex::new(vec![
        ("503 Service Unavailable", b"busy".to_vec()),
        ("200 OK", red),
        ("503 Service Unavailable", b"offline".to_vec()),
        ("200 OK", green),
        ("200 OK", blue),
    ]));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let script = responses.clone();
    std::thread::spawn(move || {
        while !script.lock().unwrap().is_empty() {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let next = {
                let mut guard = script.lock().unwrap();
                if guard.is_empty() {
                    break;
                }
                guard.remove(0)
            };
            let header = format!(
                "HTTP/1.1 {}\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                next.0,
                next.1.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&next.1);
        }
    });

    let server_url = format!("http://{addr}");
    let make_account = || {
        Account::for_test(
            AuthSession {
                refresh_token: None,
                server: server_url.clone(),
                username: "alice".into(),
                token: "tok".into(),
                is_admin: false,
            },
            Vec::new(),
        )
    };
    let library = Library {
        folders: vec![],
        id: "lib-1".into(),
        name: "Books".into(),
        media_type: "book".into(),
    };
    let mut raw = demo_books().remove(0);
    raw.id = "b1".into();
    raw.remote_id = Some("b1".into());
    raw.source_kind = SourceKind::Server;
    raw.has_cover = true;

    let (tx, rx) = mpsc::channel();
    let mut state = State::default();
    state.cover_cache_dir = Some(cache.0.clone());
    state.storage.test_ui = Some(tx);
    state.server_sources.push(ServerSourceConfig {
        media_type: "book".into(),
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        id: "srv-1".into(),
        name: "ABS".into(),
        server: server_url.clone(),
        username: "alice".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Books".into()),
        enabled: true,
    });
    let catalog = || crate::state::sources::ServerCatalog {
        account: make_account(),
        library: library.clone(),
        books: vec![raw.clone()],
        podcasts: vec![],
    };
    state.apply_server_catalog("srv-1", catalog());
    let full_id = "srv-1:b1".to_owned();
    // 1. Initial cover fetch fails transiently (503): not marked permanently missing.
    drain_ui(&mut state, &rx);
    assert!(!state.covers_missing.contains(&full_id));
    assert!(state.covers_retry_after.contains_key(&full_id));

    // 2. Reopening an already-cached detail retries immediately and loads red v1.
    let cached_book = state.book(&full_id).unwrap().clone();
    state.detail_cache.insert(full_id.clone(), cached_book);
    let mut app_tx = hobel::Tx::default();
    state.request_detail(full_id.clone(), &mut app_tx);
    drain_ui(&mut state, &rx);
    assert_eq!(state.covers[0].1.wait(), Ok([12, 12]));
    assert_eq!(first_rgba(&state, &full_id), [210, 40, 40, 255]);

    // 3. Refreshing catalog marks stale; transient 503 preserves existing red v1 art.
    state.apply_server_catalog("srv-1", catalog());
    drain_ui(&mut state, &rx);
    assert!(state.covers_stale.contains(&full_id));
    assert!(state.covers_retry_after.contains_key(&full_id));
    assert_eq!(first_rgba(&state, &full_id), [210, 40, 40, 255]);

    // 4. Reconnect clears backoff and fetches green v2, replacing RAM and disk cache.
    state.clear_cover_failures();
    state.queue_cover_loads();
    drain_ui(&mut state, &rx);
    assert!(!state.covers_stale.contains(&full_id));
    assert_eq!(state.covers[0].1.wait(), Ok([14, 14]));
    assert_eq!(first_rgba(&state, &full_id), [40, 200, 50, 255]);

    // 5. Restart with stale disk cache still revalidates against server and gets blue v3.
    let (tx2, rx2) = mpsc::channel();
    let mut restarted = State::default();
    restarted.cover_cache_dir = Some(cache.0.clone());
    restarted.storage.test_ui = Some(tx2);
    restarted
        .server_sources
        .push(state.server_sources[0].clone());
    restarted.apply_server_catalog("srv-1", catalog());
    drain_ui(&mut restarted, &rx2);
    assert_eq!(restarted.covers[0].1.wait(), Ok([16, 16]));
    assert_eq!(first_rgba(&restarted, &full_id), [40, 80, 230, 255]);
    assert!(responses.lock().unwrap().is_empty());
}
