use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use hobel::connectivity::NetworkStatus;
use hobel::test::{By, TestApp};

use super::{DownloadStatus, Downloads, Job};
use crate::api::{AudioTrack, PlaySession};
use crate::downloads::{RemoteTrack, Store};
use crate::model::{AppTab, AuthSession, Book, Route, demo_books};
use crate::sources::{ServerSourceConfig, SourceKind};
use crate::state::ActiveDialog;
use crate::{State, spec};

fn temp_root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("oa-sd-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

fn server_book(id: &str, title: &str, duration: f64) -> Book {
    let mut book = demo_books().remove(0);
    book.id = id.into();
    book.source_id = "srv-1".into();
    book.source_name = "ABS".into();
    book.source_kind = SourceKind::Server;
    book.remote_id = Some(id.strip_prefix("srv-1:").unwrap_or(id).into());
    book.title = title.into();
    book.duration = duration;
    book.position = 0.0;
    book.finished = false;
    book
}

fn seeded_state(root: &PathBuf, books: Vec<Book>, network: NetworkStatus) -> State {
    let store = Store::at(root);
    let mut state = State::default();
    state.downloads = Downloads::new(store.clone());
    state.player.files = store;
    state.network_status = network;
    state.server_sources.push(ServerSourceConfig {
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        media_type: "book".into(),
        id: "srv-1".into(),
        name: "ABS".into(),
        server: "http://127.0.0.1:1".into(),
        username: "tester".into(),
        library_id: Some("lib-1".into()),
        library_name: Some("Audiobooks".into()),
        enabled: true,
    });
    state.server_sessions.insert(
        "srv-1".into(),
        AuthSession {
            refresh_token: None,
            is_admin: Default::default(),
            server: "http://127.0.0.1:1".into(),
            username: "tester".into(),
            token: "tok".into(),
        },
    );
    state.source_books.insert("srv-1".into(), books);
    state.rebuild_merged_catalog();
    state.onboarding.open = false;
    state
}

fn pin_complete_book(store: &Store, book: &Book, track_count: usize, bytes_per_track: usize) {
    let tracks: Vec<RemoteTrack> = (0..track_count)
        .map(|i| RemoteTrack {
            content_url: format!("/api/items/{}/file/{i}", book.id),
            start_offset: i as f64 * 100.0,
            duration: 100.0,
            mime_type: "audio/mp4".into(),
            size: bytes_per_track as u64,
        })
        .collect();
    assert!(store.track_book(book, &tracks, true, 10));
    for idx in 0..track_count {
        let (_, dest) = store.part_and_final(&book.id, idx).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, vec![b'a'; bytes_per_track]).unwrap();
        store
            .finish_track(&book.id, idx, bytes_per_track as u64)
            .unwrap();
    }
}

fn wifi() -> NetworkStatus {
    NetworkStatus {
        online: true,
        metered: false,
        ..NetworkStatus::unknown()
    }
}

fn cellular() -> NetworkStatus {
    NetworkStatus {
        online: true,
        metered: true,
        ..NetworkStatus::unknown()
    }
}

#[test]
fn download_status_distinguishes_waiting_for_wifi_queued_unknown_length_failed_and_cancelled() {
    let root = temp_root("status");
    let b1 = server_book("srv-1:b1", "Cellular Book", 300.0);
    let mut state = seeded_state(&root, vec![b1.clone()], cellular());
    state.downloads.allow_mobile = false;

    let remote_tracks = vec![RemoteTrack {
        content_url: "/api/items/b1/file/0".into(),
        start_offset: 0.0,
        duration: 300.0,
        mime_type: "audio/mp4".into(),
        size: 0,
    }];
    let update = state
        .downloads
        .store
        .upsert_book(&b1, &remote_tracks, true, 1)
        .unwrap();
    state.downloads.store.save(&b1.id).unwrap();

    let mut app = TestApp::phone(state, spec().view);
    app.runtime_mut().update(|s, _| {
        s.queue_missing_tracks("srv-1:b1", true, false, update.generation);
    });
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::WaitingForWifi
    );
    let (part, _) = app
        .state()
        .downloads
        .store
        .part_and_final("srv-1:b1", 0)
        .unwrap();
    assert!(!part.exists(), "no payload bytes when blocked on cellular");

    // Open Book Detail on cellular and verify explicit Cancel button alongside Waiting for Wi-Fi.
    app.runtime_mut().update(|s, _| {
        s.nav.push(Route::BookDetail("srv-1:b1".into()));
    });
    app.settle();
    assert!(app.find_text("Waiting for Wi-Fi").is_some());
    assert!(app.find_key("detail-download-cancel").is_some());

    // Switching to Wi-Fi makes the queued book eligible (`Queued`).
    app.runtime_mut().update(|s, _| {
        s.network_status = wifi();
    });
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::Queued
    );

    // Active download with unknown catalog & response length reports `Downloading(None)` (indeterminate).
    app.runtime_mut().update(|s, _| {
        let job = Job {
            book_id: "srv-1:b1".into(),
            track: 0,
            pinned: true,
            generation: update.generation,
        };
        s.downloads.inflight = Some((job, Arc::new(AtomicBool::new(false))));
        s.download_progress("srv-1:b1", 0, update.generation, 250, 0);
    });
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::Downloading(None)
    );
    app.settle();
    assert!(app.find_text("Downloading…").is_some());

    // Once response header supplies a total, progress clamps cleanly within 0..=100%.
    app.runtime_mut().update(|s, _| {
        s.download_progress("srv-1:b1", 0, update.generation, 500, 1000);
    });
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::Downloading(Some(0.5))
    );
    app.runtime_mut().update(|s, _| {
        s.download_progress("srv-1:b1", 0, update.generation, 1500, 1000);
    });
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::Downloading(Some(1.0))
    );

    // Changed length / failed verification surfaces `Failed` with explicit Retry and Cancel.
    app.runtime_mut().update(|s, tx| {
        let job = Job {
            book_id: "srv-1:b1".into(),
            track: 0,
            pinned: true,
            generation: update.generation,
        };
        s.download_finished(
            job,
            Err("The downloaded file does not have the announced size.".into()),
            tx,
        );
    });
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::Failed
    );
    app.settle();
    assert!(app.find_key("detail-download-retry").is_some());
    assert!(app.find_key("detail-download-cancel").is_some());

    // BookMenu also offers Retry and Remove on Failed.
    app.runtime_mut().update(|s, _| {
        s.active_dialog = Some(ActiveDialog::BookMenu("srv-1:b1".into()));
    });
    app.settle();
    assert!(app.find_key("bm-download-retry").is_some());
    assert!(app.find_key("bm-download").is_some());
    app.runtime_mut().update(|s, _| s.active_dialog = None);
    app.settle();

    // Explicit Cancel clears the failed download back to NotDownloaded.
    app.tap_key("detail-download-cancel");
    app.settle();
    assert_eq!(
        app.state().download_status("srv-1:b1"),
        DownloadStatus::NotDownloaded
    );
    assert!(app.find_key("detail-download").is_some());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stale_manifest_is_reconciled_before_playback_and_late_worker_cannot_overwrite() {
    let root = temp_root("reconcile");
    let b1 = server_book("srv-1:b1", "Changing Tracks", 300.0);
    let mut state = seeded_state(&root, vec![b1.clone()], wifi());

    // Seed an initial 1-track cached manifest at generation 1.
    let old_tracks = vec![RemoteTrack {
        content_url: "/api/items/b1/file/old-0".into(),
        start_offset: 0.0,
        duration: 300.0,
        mime_type: "audio/mp4".into(),
        size: 100,
    }];
    let u1 = state
        .downloads
        .store
        .upsert_book(&b1, &old_tracks, false, 1)
        .unwrap();
    let (_, old_dest) = state.downloads.store.part_and_final(&b1.id, 0).unwrap();
    std::fs::create_dir_all(old_dest.parent().unwrap()).unwrap();
    std::fs::write(&old_dest, vec![b'o'; 100]).unwrap();
    state.downloads.store.finish_track(&b1.id, 0, 100).unwrap();
    state.enqueue_download(
        Job {
            book_id: b1.id.clone(),
            track: 0,
            pinned: false,
            generation: u1.generation,
        },
        true,
    );

    let mk_audio = |n: usize, tag: &str| -> Vec<AudioTrack> {
        (0..n)
            .map(|i| AudioTrack {
                index: Default::default(),
                content_url: format!("/api/items/b1/file/{tag}-{i}"),
                duration: 100.0,
                start_offset: i as f64 * 100.0,
                mime_type: "audio/mp4".into(),
            })
            .collect()
    };

    // 1 -> 3 tracks, reorder, replace, shrink.
    let three = mk_audio(3, "v2");
    state.reconcile_streaming_manifest(&b1, &three);
    assert!(state.downloads.store.matches_session(&b1.id, &three));
    assert!(state.downloads.queue.is_empty());
    assert!(state.downloads.store.cached_track(&b1.id, 0).is_none());

    let mut reordered = three.clone();
    reordered.swap(0, 2);
    state.reconcile_streaming_manifest(&b1, &reordered);
    assert!(!state.downloads.store.matches_session(&b1.id, &three));
    assert!(state.downloads.store.matches_session(&b1.id, &reordered));

    let replaced = mk_audio(3, "v3");
    state.reconcile_streaming_manifest(&b1, &replaced);
    assert!(state.downloads.store.matches_session(&b1.id, &replaced));

    let shrunk = mk_audio(1, "v4");
    state.reconcile_streaming_manifest(&b1, &shrunk);
    assert!(state.downloads.store.matches_session(&b1.id, &shrunk));
    assert!(state.downloads.store.cached_track(&b1.id, 2).is_none());

    // Old job completing last is rejected without modifying current manifest.
    let current_gen = state.downloads.store.manifest(&b1.id).unwrap().generation;
    assert!(current_gen > u1.generation);
    let mut app = TestApp::phone(state, spec().view);
    app.runtime_mut().update(|s, tx| {
        s.download_finished(
            Job {
                book_id: "srv-1:b1".into(),
                track: 0,
                pinned: false,
                generation: u1.generation,
            },
            Ok(100),
            tx,
        );
    });
    assert!(
        app.state()
            .downloads
            .store
            .matches_session("srv-1:b1", &shrunk)
    );
    assert!(
        app.state()
            .downloads
            .store
            .cached_track("srv-1:b1", 0)
            .is_none()
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cleared_or_evicted_streaming_window_recreates_once_when_returning_to_track() {
    let root = temp_root("window");
    let b1 = server_book("srv-1:stream", "Streamed Book", 400.0);
    let mut local_book = demo_books().remove(0);
    local_book.id = "loc-1:local".into();
    let state = seeded_state(&root, vec![b1.clone(), local_book.clone()], wifi());
    let mut app = TestApp::phone(state, spec().view);

    let session = PlaySession {
        id: "sess-1".into(),
        audio_tracks: (0..4)
            .map(|i| AudioTrack {
                index: Default::default(),
                content_url: format!("/api/items/stream/file/{i}"),
                duration: 100.0,
                start_offset: i as f64 * 100.0,
                mime_type: "audio/mp4".into(),
            })
            .collect(),
    };

    // Start streaming track 2 (position 220s).
    app.runtime_mut().update({
        let b1 = b1.clone();
        let session = session.clone();
        move |s, tx| {
            let client = s.client_for("srv-1").unwrap();
            s.player
                .play_book(b1, client, session, Some(220.0), tx.clock())
                .unwrap();
            s.cache_around_playback();
        }
    });
    let queued_tracks = |s: &State| -> Vec<usize> {
        let mut tracks: Vec<usize> = s
            .downloads
            .queue
            .iter()
            .filter(|j| j.book_id == "srv-1:stream")
            .map(|j| j.track)
            .collect();
        tracks.sort();
        tracks
    };
    assert_eq!(queued_tracks(app.state()), vec![2, 3]);

    // Switch to a local/demo book, clear listening cache, then return to track 2.
    app.runtime_mut().update({
        let local_book = local_book.clone();
        move |s, tx| {
            s.player.load_demo(local_book, tx.clock(), false);
            s.cache_around_playback();
            s.clear_listening_cache(tx);
        }
    });
    assert!(
        app.state()
            .downloads
            .store
            .manifest("srv-1:stream")
            .is_none()
    );

    app.runtime_mut().update({
        let b1 = b1.clone();
        let session = session.clone();
        move |s, tx| {
            let client = s.client_for("srv-1").unwrap();
            s.reconcile_streaming_manifest(&b1, &session.audio_tracks);
            s.player
                .play_book(b1, client, session, Some(220.0), tx.clock())
                .unwrap();
            s.cache_around_playback();
        }
    });
    assert_eq!(queued_tracks(app.state()), vec![2, 3]);

    // Calling cache_around_playback again does not duplicate queued jobs.
    app.runtime_mut().update(|s, _| s.cache_around_playback());
    assert_eq!(queued_tracks(app.state()), vec![2, 3]);

    // Simulate track 2 and 3 becoming cached, then evicted while away, then returning to track 2.
    app.runtime_mut().update({
        let local_book = local_book.clone();
        move |s, tx| {
            let plan = s
                .downloads
                .store
                .evict_tracks(&[("srv-1:stream".into(), 2), ("srv-1:stream".into(), 3)]);
            s.downloads.store.apply_eviction(plan);
            s.downloads.queue.clear();
            s.player.load_demo(local_book, tx.clock(), false);
            s.cache_around_playback();
        }
    });
    app.runtime_mut().update(move |s, tx| {
        let client = s.client_for("srv-1").unwrap();
        s.player
            .play_book(b1, client, session, Some(220.0), tx.clock())
            .unwrap();
        s.cache_around_playback();
    });
    assert_eq!(queued_tracks(app.state()), vec![2, 3]);

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn cache_limit_never_exceeded_when_unpinning_playing_book_or_loading_startup() {
    let root = temp_root("unpin-startup");
    let big = server_book("srv-1:big", "Huge Book", 300.0);
    let huge_tracks: Vec<RemoteTrack> = (0..3)
        .map(|i| RemoteTrack {
            content_url: format!("/api/items/big/file/{i}"),
            start_offset: i as f64 * 100.0,
            duration: 100.0,
            mime_type: "audio/mp4".into(),
            size: 400_000_000,
        })
        .collect();

    // 1. Startup with 1.2 GB of unpinned cache enforces CACHE_LIMIT_BYTES on downloads_loaded().
    {
        let store = Store::at(&root);
        assert!(store.track_book(&big, &huge_tracks, false, 1));
        for (idx, ms) in [(0, 10), (1, 20), (2, 30)] {
            let (_, dest) = store.part_and_final(&big.id, idx).unwrap();
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            let f = std::fs::File::create(&dest).unwrap();
            f.set_len(400_000_000).unwrap();
            store.touch_track(&big.id, idx, ms);
            store.finish_track(&big.id, idx, 400_000_000).unwrap();
        }
        let mut state = seeded_state(&root, vec![big.clone()], wifi());
        state.downloads.store.load();
        state.downloads_loaded();
        assert_eq!(state.downloads.store.usage(), (0, 800_000_000));
        assert!(state.downloads.store.cached_track(&big.id, 0).is_none());
        assert!(state.downloads.store.cached_track(&big.id, 2).is_some());
    }

    // 2. Unpinning a 1.2 GB playing book immediately evicts oldest non-playing tracks.
    let _ = std::fs::remove_dir_all(&root);
    let root = temp_root("unpin-playing");
    let store = Store::at(&root);
    assert!(store.track_book(&big, &huge_tracks, true, 1));
    for (idx, ms) in [(0, 10), (1, 20), (2, 30)] {
        let (_, dest) = store.part_and_final(&big.id, idx).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let f = std::fs::File::create(&dest).unwrap();
        f.set_len(400_000_000).unwrap();
        store.touch_track(&big.id, idx, ms);
        store.finish_track(&big.id, idx, 400_000_000).unwrap();
    }
    let state = seeded_state(&root, vec![big.clone()], wifi());
    state.downloads.store.load();
    let mut app = TestApp::phone(state, spec().view);
    app.runtime_mut().update(|s, tx| {
        assert!(s.play_downloaded(big.clone(), Some(250.0), tx));
        s.remove_download("srv-1:big", tx);
    });
    assert_eq!(app.state().downloads.store.usage(), (0, 800_000_000));
    assert!(
        app.state()
            .downloads
            .store
            .cached_track("srv-1:big", 0)
            .is_none()
    );
    assert!(
        app.state()
            .downloads
            .store
            .cached_track("srv-1:big", 2)
            .is_some()
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn settings_manages_downloads_separately_from_cache_and_grid_shows_badge() {
    let root = temp_root("manage");
    let b1 = server_book("srv-1:b1", "Pinned Alpha", 300.0);
    let b2 = server_book("srv-1:b2", "Pinned Beta", 300.0);
    let b3 = server_book("srv-1:b3", "Cached Stream", 300.0);
    let mut state = seeded_state(&root, vec![b1.clone(), b2.clone(), b3.clone()], wifi());
    pin_complete_book(&state.downloads.store, &b1, 1, 1024);
    pin_complete_book(&state.downloads.store, &b2, 1, 2048);

    // Seed an unpinned cached track for b3.
    let cached_track = vec![RemoteTrack {
        content_url: "/api/items/b3/file/0".into(),
        start_offset: 0.0,
        duration: 100.0,
        mime_type: "audio/mp4".into(),
        size: 512,
    }];
    state
        .downloads
        .store
        .track_book(&b3, &cached_track, false, 1);
    let (_, b3_dest) = state.downloads.store.part_and_final(&b3.id, 0).unwrap();
    std::fs::create_dir_all(b3_dest.parent().unwrap()).unwrap();
    std::fs::write(&b3_dest, vec![b'c'; 512]).unwrap();
    state.downloads.store.finish_track(&b3.id, 0, 512).unwrap();

    // Go offline and verify both pinned titles pass the Downloaded filter and get grid badges.
    state.network_status = NetworkStatus {
        online: false,
        ..NetworkStatus::unknown()
    };
    state.nav.select(AppTab::Library);
    state.library_subtab = crate::model::LibrarySubTab::Audiobooks;
    state.grid_mode = true;
    state.set_downloaded_filter(Some(true));

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    assert_eq!(app.state().filtered_sorted_books().len(), 2);
    assert!(app.find_key("tile-downloaded-srv-1:b1").is_some());
    assert!(app.find_key("tile-downloaded-srv-1:b2").is_some());
    assert!(app.find_key("tile-downloaded-srv-1:b3").is_none());

    let scroll_to = |app: &mut TestApp<State>, key: &str| {
        for _ in 0..16 {
            if let Some(e) = app.find_key(key) {
                if e.visible[3] >= e.rect[3] && e.rect[3] > 0.0 {
                    return;
                }
                if e.rect[1] < 120.0 {
                    app.drag((195.0, 300.0), (195.0, 600.0), 40);
                } else {
                    app.drag((195.0, 600.0), (195.0, 260.0), 40);
                }
            } else {
                app.drag((195.0, 600.0), (195.0, 260.0), 40);
            }
            app.settle();
        }
        panic!("could not scroll to {key}");
    };

    // Open Profile/Settings and check Downloads section lists both pinned books separately from cache.
    app.runtime_mut()
        .update(|s, _| s.select_tab(AppTab::Settings));
    app.settle();
    scroll_to(&mut app, "settings-downloads-list");
    assert!(app.find_key("dl-row-srv-1:b1").is_some());
    assert!(app.find_key("dl-row-srv-1:b2").is_some());
    app.assert_a11y_guidelines();

    // Clear listening cache: unpinned b3 disappears, pinned b1 and b2 remain intact.
    scroll_to(&mut app, "settings-clear-cache");
    app.click(By::key("settings-clear-cache"));
    app.settle();
    assert_eq!(app.state().downloads.store.usage().1, 0);
    assert!(app.state().downloads.store.is_complete("srv-1:b1"));
    assert!(app.state().downloads.store.is_complete("srv-1:b2"));

    // Remove one downloaded title.
    scroll_to(&mut app, "dl-remove-srv-1:b1");
    app.click(By::key("dl-remove-srv-1:b1"));
    app.settle();
    assert!(app.state().downloads.store.manifest("srv-1:b1").is_none());
    assert!(app.state().downloads.store.is_complete("srv-1:b2"));

    // Start bulk removal, cancel, verify b2 survives, then confirm bulk removal.
    scroll_to(&mut app, "settings-remove-all-downloads");
    app.click(By::key("settings-remove-all-downloads"));
    app.settle();
    assert!(app.find_key("settings-remove-all-confirm").is_some());
    scroll_to(&mut app, "settings-remove-all-cancel");
    app.click(By::key("settings-remove-all-cancel"));
    app.settle();
    assert!(app.state().downloads.store.is_complete("srv-1:b2"));

    scroll_to(&mut app, "settings-remove-all-downloads");
    app.click(By::key("settings-remove-all-downloads"));
    app.settle();
    scroll_to(&mut app, "settings-remove-all-ok");
    app.click(By::key("settings-remove-all-ok"));
    app.settle();
    assert_eq!(app.state().downloads.store.usage().0, 0);
    assert!(app.find_key("settings-downloads-list").is_none());
    assert!(app.find_text("No downloaded books yet.").is_some());

    let _ = std::fs::remove_dir_all(&root);
}

fn wait_for_touch(store: &Store, id: &str) {
    let (_, track) = store.part_and_final(id, 0).unwrap();
    let path = track.with_file_name("manifest.json");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        if let Ok(bytes) = std::fs::read(&path) {
            let saved: crate::downloads::Manifest = serde_json::from_slice(&bytes).unwrap();
            if saved.tracks[0].last_used_ms > 1 {
                return;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "cache touch was not published"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn offline_play_persists_track_recency_to_manifest() {
    let root = temp_root("touch-persist");
    let b1 = server_book("srv-1:offline", "Offline Book", 200.0);
    let state = seeded_state(&root, vec![b1.clone()], NetworkStatus::unknown());
    pin_complete_book(&state.downloads.store, &b1, 2, 16);
    state.downloads.store.touch_track(&b1.id, 0, 1);
    state.downloads.store.save(&b1.id).unwrap();

    let mut app = TestApp::phone(state, spec().view);
    app.runtime_mut().update(|s, tx| {
        s.play_downloaded(b1.clone(), Some(5.0), tx);
    });
    wait_for_touch(&app.state().downloads.store, &b1.id);
    let reopened = Store::at(&root);
    reopened.load();
    let touched = reopened.manifest("srv-1:offline").unwrap().tracks[0].last_used_ms;
    assert!(
        touched > 1,
        "expected persisted touch timestamp > 1, got {touched}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn downloaded_book_plays_without_credentials_and_recovers_from_corrupt_track() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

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

    // 1. Complete download plays offline with no credentials (`server_sessions` empty).
    let root = temp_root("no-creds-offline");
    let mut book = server_book("srv-1:dl-book", "Downloaded", 12.0);
    book.chapters = vec![crate::model::Chapter {
        id: 0,
        start: 0.0,
        end: 12.0,
        title: "Ch 1".into(),
    }];
    book.chapter_count = 1;
    let mut state = seeded_state(&root, vec![book.clone()], NetworkStatus::unknown());
    state.server_sessions.clear();
    let wav = wav_bytes(6.0);
    let tracks: Vec<RemoteTrack> = (0..2)
        .map(|i| RemoteTrack {
            content_url: format!("/api/items/dl-book/file/{i}"),
            start_offset: i as f64 * 6.0,
            duration: 6.0,
            mime_type: "audio/wav".into(),
            size: wav.len() as u64,
        })
        .collect();
    assert!(state.downloads.store.track_book(&book, &tracks, true, 10));
    for idx in 0..2 {
        let (_, dest) = state.downloads.store.part_and_final(&book.id, idx).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, &wav).unwrap();
        state
            .downloads
            .store
            .finish_track(&book.id, idx, wav.len() as u64)
            .unwrap();
    }

    let mut app = TestApp::phone(state, spec().view);
    app.runtime_mut().update(|s, tx| {
        s.play_book("srv-1:dl-book", Some(1.0), tx);
    });
    app.settle();
    assert!(app.state().player.is_playing());
    assert!(app.state().player.error.is_none());

    // 2. Delete track 1 while offline with no credentials: transition invalidates track 1, stays paused, keeps position.
    let track1_path = app
        .state()
        .downloads
        .store
        .cached_track("srv-1:dl-book", 1)
        .unwrap();
    std::fs::remove_file(&track1_path).unwrap();
    app.runtime_mut().update(|s, tx| {
        s.player.seek(7.0);
        s.playback_changed(tx);
    });
    app.settle();
    assert!(!app.state().player.is_playing());
    assert!(app.state().player.error.is_some());
    assert!(
        app.state()
            .downloads
            .store
            .cached_track("srv-1:dl-book", 1)
            .is_none()
    );
    assert!(
        !app.state()
            .downloads
            .store
            .manifest("srv-1:dl-book")
            .unwrap()
            .complete()
    );
    let _ = std::fs::remove_dir_all(&root);

    // 3. Online with credentials and a corrupt (missing) track 0: invalidates and falls back to streaming.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server_url = format!("http://127.0.0.1:{port}");
    let stop = Arc::new(AtomicBool::new(false));
    let saw_play = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    let saw_play_bg = saw_play.clone();
    let wav_for_srv = wav.clone();
    let srv_thread = std::thread::spawn(move || {
        while !stop_bg.load(std::sync::atomic::Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let first = req.lines().next().unwrap_or("");
                    if first.starts_with("POST /api/items/dl-book/play") {
                        saw_play_bg.store(true, std::sync::atomic::Ordering::Release);
                        let body = serde_json::json!({
                            "id": "sess-fallback",
                            "libraryItemId": "dl-book",
                            "currentTime": 0.0,
                            "duration": 12.0,
                            "audioTracks": [
                                {
                                    "index": 0,
                                    "startOffset": 0.0,
                                    "duration": 6.0,
                                    "title": "T0",
                                    "contentUrl": "/api/items/dl-book/file/0",
                                    "mimeType": "audio/wav"
                                },
                                {
                                    "index": 1,
                                    "startOffset": 6.0,
                                    "duration": 6.0,
                                    "title": "T1",
                                    "contentUrl": "/api/items/dl-book/file/1",
                                    "mimeType": "audio/wav"
                                }
                            ],
                            "chapters": [{"id": 0, "start": 0.0, "end": 12.0, "title": "Ch 1"}]
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    } else if first.starts_with("GET /api/items/dl-book/file/0") {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            wav_for_srv.len()
                        );
                        let _ = stream.write_all(head.as_bytes());
                        let _ = stream.write_all(&wav_for_srv);
                    } else {
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                        );
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    let root = temp_root("corrupt-online");
    let mut state = seeded_state(&root, vec![book.clone()], wifi());
    state.server_sources[0].server = server_url.clone();
    state.server_sessions.get_mut("srv-1").unwrap().server = server_url;
    assert!(state.downloads.store.track_book(&book, &tracks, true, 10));
    for idx in 0..2 {
        let (_, dest) = state.downloads.store.part_and_final(&book.id, idx).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, &wav).unwrap();
        state
            .downloads
            .store
            .finish_track(&book.id, idx, wav.len() as u64)
            .unwrap();
    }
    // Overwrite track 0 with corrupt bytes of matching size so async playback fails and falls back.
    let track0_path = state
        .downloads
        .store
        .cached_track("srv-1:dl-book", 0)
        .unwrap();
    std::fs::write(&track0_path, vec![b'X'; wav.len()]).unwrap();

    let (ui_tx, ui_rx) = std::sync::mpsc::channel();
    state.storage.test_ui = Some(ui_tx);
    let cell = std::sync::Mutex::new(Some(state));
    let app_builder = hobel::App::new(crate::spec());
    let handle = app_builder.handle();
    let app_builder = app_builder.init(move || {
        let mut s = cell.lock().unwrap().take().unwrap();
        s.handle = Some(handle.clone());
        s
    });
    let mut app = TestApp::from_app(app_builder);
    app.settle();
    app.runtime_mut().update(|s, tx| {
        s.play_book("srv-1:dl-book", Some(1.5), tx);
    });
    for _ in 0..50 {
        while let Ok(cb) = ui_rx.try_recv() {
            app.runtime_mut().update(|s, tx| cb(s, tx));
        }
        app.settle();
        if saw_play.load(std::sync::atomic::Ordering::Acquire) && app.state().player.is_playing() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    stop.store(true, std::sync::atomic::Ordering::Release);
    let _ = srv_thread.join();

    assert!(saw_play.load(std::sync::atomic::Ordering::Acquire));
    assert!(app.state().player.is_playing());
    assert!(
        app.state()
            .downloads
            .store
            .cached_track("srv-1:dl-book", 0)
            .is_none(),
        "failed={:?} manifest={:?}",
        app.state().downloads.failed,
        app.state().downloads.store.manifest("srv-1:dl-book"),
    );
    let _ = std::fs::remove_dir_all(&root);
}

pub mod live_tests {
    use std::sync::atomic::AtomicBool;

    use crate::api::Client;
    use crate::downloads::{Store, fetch};
    use crate::sources::{SourceKind, tag_server_book};
    use crate::state::State;

    /// Downloads a real book from the Audiobookshelf dev server (see `scripts/dev-library.sh`),
    /// resumes a cut-off download, and plays the book with the network marked offline.
    #[test]
    #[allow(clippy::field_reassign_with_default)]
    fn a_downloaded_book_resumes_and_plays_offline() {
        if std::env::var_os("OPENAUDIBLE_REQUIRE_LIVE").is_some() {
            for key in [
                "OPENAUDIBLE_TEST_SERVER",
                "OPENAUDIBLE_TEST_USERNAME",
                "OPENAUDIBLE_TEST_PASSWORD",
            ] {
                assert!(
                    std::env::var(key).is_ok_and(|s| !s.is_empty()),
                    "missing {key}"
                );
            }
        }
        let Some(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
        else {
            eprintln!("Set OPENAUDIBLE_TEST_PASSWORD to test downloads against Audiobookshelf.");
            return;
        };
        let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
            .unwrap_or_else(|_| "http://127.0.0.1:13378".into());
        let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "dev".into());
        let (client, book, tracks) = pollster::block_on(async {
            let account = Client::new(&server)
                .unwrap()
                .login(&username, &password)
                .await
                .unwrap();
            let client = Client::authorized(&account.session).unwrap();
            let wanted = std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY").ok();
            let library = client
                .fetch_libraries()
                .await
                .unwrap()
                .into_iter()
                .find(|l| {
                    l.media_type == "book" && wanted.as_ref().is_none_or(|name| name == &l.name)
                })
                .unwrap();
            let raw = client
                .fetch_library_items(&library.id)
                .await
                .unwrap()
                .into_iter()
                .filter(|b| b.chapter_count > 0)
                .min_by(|a, b| a.duration.total_cmp(&b.duration))
                .unwrap();
            let remote = raw.remote_id.clone().unwrap();
            let mut book = tag_server_book(raw, "srv-1", "ABS");
            let (chapters, tracks) = client.fetch_item_tracks(&remote).await.unwrap();
            assert!(!chapters.is_empty());
            book.chapters = chapters;
            (client, book, tracks)
        });
        assert!(!tracks.is_empty() && tracks.iter().all(|t| t.size > 0));

        let root = std::env::temp_dir().join(format!("oa-live-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(&root);
        assert!(store.track_book(&book, &tracks, true, 1));
        let cancel = AtomicBool::new(false);
        for (i, track) in tracks.iter().enumerate() {
            let (part, dest) = store.part_and_final(&book.id, i).unwrap();
            let stream = client.stream(&track.content_url).unwrap();
            if i == 0 {
                // A download cut off half-way continues from where it stopped.
                fetch(
                    &stream.url,
                    &stream.authorization,
                    &part,
                    &dest,
                    &cancel,
                    |_, _| {},
                )
                .unwrap();
                let bytes = std::fs::read(&dest).unwrap();
                std::fs::remove_file(&dest).unwrap();
                std::fs::write(&part, &bytes[..bytes.len() / 2]).unwrap();
            }
            let size = fetch(
                &stream.url,
                &stream.authorization,
                &part,
                &dest,
                &cancel,
                |_, _| {},
            )
            .unwrap();
            assert_eq!(size, track.size);
            assert_eq!(std::fs::metadata(&dest).unwrap().len(), track.size);
            store.finish_track(&book.id, i, size).unwrap();
        }
        assert!(store.is_complete(&book.id));

        let mut state = State::default();
        state.downloads = super::super::Downloads::new(store.clone());
        state.player.files = store;
        state.network_status = hobel::connectivity::NetworkStatus {
            online: false,
            ..hobel::connectivity::NetworkStatus::unknown()
        };
        let mut sparse = book.clone();
        sparse.chapters.clear();
        sparse.position = 1.25;
        state.source_books.insert("srv-1".into(), vec![sparse]);
        state
            .server_sources
            .push(crate::sources::ServerSourceConfig {
                auth_kind: crate::sources::ServerAuthKind::Password,
                user_context: None,
                media_type: "book".into(),
                id: "srv-1".into(),
                name: "ABS".into(),
                server,
                username,
                library_id: None,
                library_name: None,
                enabled: true,
            });
        state.rebuild_merged_catalog();
        let mut app = hobel::test::TestApp::phone(state, crate::spec().view);
        let id = book.id.clone();
        app.runtime_mut()
            .update(move |s, tx| s.play_book(&id, None, tx));
        let playing = app.state().player.book().unwrap();
        assert_eq!(playing.id, book.id);
        assert_eq!(playing.chapters.len(), book.chapters.len());
        assert_eq!(playing.position, 1.25);
        assert_eq!(playing.source_kind, SourceKind::Server);
        assert!(
            app.state().player.error.is_none(),
            "{:?}",
            app.state().player.error
        );
        assert!(
            app.state().toast_msg.is_none(),
            "{:?}",
            app.state().toast_msg
        );
        super::wait_for_touch(&app.state().downloads.store, &book.id);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
