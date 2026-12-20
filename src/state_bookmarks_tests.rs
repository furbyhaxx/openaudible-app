use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "open-audible-bookmarks-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn offline_status() -> hobel::connectivity::NetworkStatus {
    hobel::connectivity::NetworkStatus {
        online: false,
        ..hobel::connectivity::NetworkStatus::unknown()
    }
}
use hobel::prefs::Prefs;
use hobel::test::TestApp;

use super::super::storage::{Settings, Storage};
use super::*;
use crate::api::{Account, Client, ServerBookmark, status_error};
use crate::i18n::LanguageMode;
use crate::local::{GroupingMode, LocalSourceConfig};
use crate::model::{AuthSession, Book, Library, demo_books};
use crate::sources::{ServerSourceConfig, SourceKind};
use crate::state::PlayerPanel;

fn server_book(source_id: &str, remote_id: &str, title: &str) -> Book {
    let mut book = demo_books().remove(0);
    book.id = format!("{source_id}:{remote_id}");
    book.source_id = source_id.into();
    book.source_name = "ABS".into();
    book.source_kind = SourceKind::Server;
    book.remote_id = Some(remote_id.into());
    book.title = title.into();
    book.position = 10.0;
    book.finished = false;
    book
}

fn srv_cfg(id: &str, server: &str, username: &str, lib: &str) -> ServerSourceConfig {
    ServerSourceConfig {
        auth_kind: crate::sources::ServerAuthKind::Password,
        user_context: None,
        media_type: "book".into(),
        id: id.into(),
        name: id.into(),
        server: server.into(),
        username: username.into(),
        library_id: Some(lib.into()),
        library_name: Some("QA Audiobooks".into()),
        enabled: true,
    }
}

fn account_for(server: &str, username: &str, bookmarks: Vec<ServerBookmark>) -> Account {
    Account::for_test(
        AuthSession {
            refresh_token: None,
            is_admin: Default::default(),
            server: server.into(),
            username: username.into(),
            token: "tok".into(),
        },
        bookmarks,
    )
}

fn library(id: &str) -> Library {
    Library {
        folders: Default::default(),
        id: id.into(),
        name: "QA Audiobooks".into(),
        media_type: "book".into(),
    }
}

fn setup_server_state(source_id: &str, item_id: &str) -> TestApp<State> {
    let mut state = State::default();
    state.onboarding.open = false;
    let book = server_book(source_id, item_id, "Dawn of Starlight");
    state.server_sources.push(srv_cfg(
        source_id,
        "http://127.0.0.1:9999",
        "alice",
        "lib-1",
    ));
    state.server_sessions.insert(
        source_id.into(),
        AuthSession {
            refresh_token: None,
            is_admin: Default::default(),
            server: "http://127.0.0.1:9999".into(),
            username: "alice".into(),
            token: "tok".into(),
        },
    );
    state
        .source_books
        .insert(source_id.into(), vec![book.clone()]);
    state.rebuild_merged_catalog();
    state.player.load_demo(book, 25.5, false);
    let mut app = TestApp::phone(state, crate::spec().view);
    app.settle();
    app
}

#[test]
fn explicit_opt_in_defaults_off_and_blocks_uploads_and_server_imports() {
    let mut app = setup_server_state("srv-1", "item-1");
    assert!(!app.state().bookmark_sync_enabled());

    app.runtime_mut().update(|s, tx| {
        s.add_clip("srv-1:item-1", Some("Local".into()), "private".into(), tx);
        s.apply_server_catalog(
            "srv-1",
            crate::state::sources::ServerCatalog {
                podcasts: vec![],
                account: account_for(
                    "http://127.0.0.1:9999",
                    "alice",
                    vec![ServerBookmark {
                        library_item_id: "item-1".into(),
                        time: 80.0,
                        title: "Remote only".into(),
                        created_at: 1,
                    }],
                ),
                library: library("lib-1"),
                books: vec![server_book("srv-1", "item-1", "Dawn of Starlight")],
            },
        );
    });

    let s = app.state();
    assert_eq!(s.bookmarks.len(), 1);
    assert_eq!(s.bookmarks[0].title, "Local");
    assert!(s.bookmark_sync.saved.records.is_empty());
    assert!(s.bookmark_sync.saved.deletes.is_empty());
    assert!(s.next_bookmark_job().is_none());
}

#[test]
fn offline_create_rename_delete_reconcile_in_both_orders_without_resurrection_or_note_loss() {
    let mut app = setup_server_state("srv-1", "item-1");

    // Opt in while offline (network_status offline or handle absent in runtime).
    app.runtime_mut().update(|s, tx| {
        s.network_status = offline_status();
        s.set_bookmark_sync(true, tx);
        s.player.seek(12.75);
        s.add_clip(
            "srv-1:item-1",
            Some("Offline A".into()),
            "keep my note".into(),
            tx,
        );
        s.player.seek(45.25);
        s.add_clip(
            "srv-1:item-1",
            Some("Synced B".into()),
            "private B".into(),
            tx,
        );
        s.player.seek(90.0);
        s.add_clip("srv-1:item-1", Some("Synced C".into()), String::new(), tx);
    });

    let ids: Vec<String> = app.state().bookmarks.iter().map(|b| b.id.clone()).collect();
    assert_eq!(ids.len(), 3);
    let (id_a, id_b, id_c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());

    // Simulate B and C already having synced earlier (with server returning rounded seconds for B!).
    app.runtime_mut().update(|s, tx| {
        s.finish_upsert_job(
            &id_b,
            "srv-1",
            1,
            true,
            Ok(ServerBookmark {
                library_item_id: "item-1".into(),
                time: 45.0,
                title: "Synced B".into(),
                created_at: 10,
            }),
            tx,
        );
        s.finish_upsert_job(
            &id_c,
            "srv-1",
            1,
            true,
            Ok(ServerBookmark {
                library_item_id: "item-1".into(),
                time: 90.0,
                title: "Synced C".into(),
                created_at: 11,
            }),
            tx,
        );
    });

    // Locally delete C (produces durable tombstone) while A is still pending create.
    app.runtime_mut().update(|s, tx| {
        s.delete_clip(&id_c, tx);
    });
    assert_eq!(app.state().bookmark_sync.saved.deletes.len(), 1);
    assert_eq!(app.state().bookmarks.len(), 2);

    // Order 1: Pull happens BEFORE push (server still has C, renamed B, and created D online).
    app.runtime_mut().update(|s, _| {
        s.reconcile_server_bookmarks(
            "srv-1",
            &[
                ServerBookmark {
                    library_item_id: "item-1".into(),
                    time: 45.0,
                    title: "Synced B renamed online".into(),
                    created_at: 10,
                },
                ServerBookmark {
                    library_item_id: "item-1".into(),
                    time: 90.0,
                    title: "Synced C".into(),
                    created_at: 11,
                },
                ServerBookmark {
                    library_item_id: "item-1".into(),
                    time: 120.5,
                    title: "Created online D".into(),
                    created_at: 12,
                },
            ],
        );
    });

    let s = app.state();
    // C MUST NOT reappear!
    assert!(!s.bookmarks.iter().any(|b| b.id == id_c));
    assert_eq!(s.bookmark_sync.saved.deletes.len(), 1);
    // A stays pending.
    let mark_a = s.bookmarks.iter().find(|b| b.id == id_a).unwrap();
    assert_eq!(mark_a.title, "Offline A");
    assert_eq!(mark_a.note, "keep my note");
    assert_eq!(s.clip_sync_badge(&id_a), Some(ClipSyncBadge::Pending));
    // B took server's new title, preserved sub-second precision (45.25) and private note ("private B")!
    let mark_b = s.bookmarks.iter().find(|b| b.id == id_b).unwrap();
    assert_eq!(mark_b.title, "Synced B renamed online");
    assert!((mark_b.time - 45.25).abs() < 1e-6);
    assert_eq!(mark_b.note, "private B");
    // D was imported cleanly without duplicating B.
    assert_eq!(s.bookmarks.len(), 3);
    assert!(
        s.bookmarks
            .iter()
            .any(|b| b.title == "Created online D" && (b.time - 120.5).abs() < 1e-6)
    );

    // Order 2: Priority checks that Delete runs BEFORE Upsert, and server deletion of B
    // (which has a private note) detaches B as LocalOnly instead of losing its note, while
    // server deletion of D (empty note) removes D cleanly.
    app.runtime_mut().update(|s, tx| {
        match s.next_bookmark_job() {
            Some((_, SyncJob::Delete(del))) => {
                assert!((del.remote_time - 90.0).abs() < 1e-6);
                s.finish_delete_job(&del, Ok(()), tx);
            }
            _ => panic!("delete must run before upsert"),
        }
        s.reconcile_server_bookmarks("srv-1", &[]);
    });

    let s = app.state();
    assert!(s.bookmark_sync.saved.deletes.is_empty());
    // D (no note) removed.
    assert!(!s.bookmarks.iter().any(|b| b.title == "Created online D"));
    // B (private note) preserved as LocalOnly, never pending upload!
    let mark_b = s.bookmarks.iter().find(|b| b.id == id_b).unwrap();
    assert_eq!(mark_b.note, "private B");
    assert_eq!(s.clip_sync_badge(&id_b), Some(ClipSyncBadge::LocalOnly));
    assert!(!s.bookmark_sync.saved.records[&id_b].pending);
}

#[test]
fn patch_404_does_not_resurrect_server_deletion_and_keeps_private_notes() {
    let mut app = setup_server_state("srv-1", "item-1");
    app.runtime_mut().update(|s, tx| {
        s.network_status = offline_status();
        s.set_bookmark_sync(true, tx);
        s.finish_pull_job("srv-1", Ok(vec![]), tx);
        s.player.seek(15.0);
        s.add_clip("srv-1:item-1", Some("Plain".into()), String::new(), tx);
        s.player.seek(30.0);
        s.add_clip("srv-1:item-1", Some("WithNote".into()), "secret".into(), tx);
    });
    let id_plain = app.state().bookmarks[0].id.clone();
    let id_note = app.state().bookmarks[1].id.clone();

    app.runtime_mut().update(|s, tx| {
        for (id, t, title) in [(&id_plain, 15.0, "Plain"), (&id_note, 30.0, "WithNote")] {
            s.finish_upsert_job(
                id,
                "srv-1",
                1,
                true,
                Ok(ServerBookmark {
                    library_item_id: "item-1".into(),
                    time: t,
                    title: title.into(),
                    created_at: 1,
                }),
                tx,
            );
        }
        // Rename both offline, then receive 404 from PATCH because another client deleted them.
        s.update_clip(&id_plain, Some("Plain v2".into()), String::new(), tx);
        s.update_clip(&id_note, Some("WithNote v2".into()), "secret".into(), tx);
        s.finish_upsert_job(&id_plain, "srv-1", 2, false, Err(status_error(404)), tx);
        s.finish_upsert_job(&id_note, "srv-1", 2, false, Err(status_error(404)), tx);
    });

    let s = app.state();
    assert!(!s.bookmarks.iter().any(|b| b.id == id_plain));
    assert!(!s.bookmark_sync.saved.records.contains_key(&id_plain));
    let kept = s.bookmarks.iter().find(|b| b.id == id_note).unwrap();
    assert_eq!(kept.note, "secret");
    assert_eq!(s.clip_sync_badge(&id_note), Some(ClipSyncBadge::LocalOnly));
    assert!(s.next_bookmark_job().is_none());
}

#[test]
fn note_only_edit_never_queues_upload_and_inflight_delete_or_edit_is_safe() {
    let mut app = setup_server_state("srv-1", "item-1");
    app.runtime_mut().update(|s, tx| {
        s.network_status = offline_status();
        s.set_bookmark_sync(true, tx);
        s.finish_pull_job("srv-1", Ok(vec![]), tx);
        s.player.seek(20.0);
        s.add_clip(
            "srv-1:item-1",
            Some("Chapter 1".into()),
            "initial".into(),
            tx,
        );
    });
    let clip_id = app.state().bookmarks[0].id.clone();

    app.runtime_mut().update(|s, tx| {
        s.finish_upsert_job(
            &clip_id,
            "srv-1",
            1,
            true,
            Ok(ServerBookmark {
                library_item_id: "item-1".into(),
                time: 20.0,
                title: "Chapter 1".into(),
                created_at: 1,
            }),
            tx,
        );
        // Edit ONLY the private note.
        s.update_clip(
            &clip_id,
            Some("Chapter 1".into()),
            "updated private".into(),
            tx,
        );
    });
    assert!(app.state().next_bookmark_job().is_none());

    // Now test in-flight POST race: create clip-2, edit while POST seq=1 is in flight -> stays pending.
    app.runtime_mut().update(|s, tx| {
        s.player.seek(55.0);
        s.add_clip("srv-1:item-1", Some("Draft".into()), String::new(), tx);
    });
    let clip2 = app.state().bookmarks[1].id.clone();
    app.runtime_mut().update(|s, tx| {
        s.update_clip(&clip2, Some("Final".into()), String::new(), tx);
        // Stale seq=1 ACK lands from before the rename:
        s.finish_upsert_job(
            &clip2,
            "srv-1",
            1,
            true,
            Ok(ServerBookmark {
                library_item_id: "item-1".into(),
                time: 55.0,
                title: "Draft".into(),
                created_at: 2,
            }),
            tx,
        );
    });
    assert!(app.state().bookmark_sync.saved.records[&clip2].pending);

    // And test deleting while POST seq=1 is in flight -> auto-enqueues PendingDelete!
    app.runtime_mut().update(|s, tx| {
        s.player.seek(70.0);
        s.add_clip("srv-1:item-1", Some("Ephemeral".into()), String::new(), tx);
    });
    let clip3 = app.state().bookmarks[2].id.clone();
    app.runtime_mut().update(|s, tx| {
        s.delete_clip(&clip3, tx);
        s.finish_upsert_job(
            &clip3,
            "srv-1",
            1,
            true,
            Ok(ServerBookmark {
                library_item_id: "item-1".into(),
                time: 70.0,
                title: "Ephemeral".into(),
                created_at: 3,
            }),
            tx,
        );
    });
    assert_eq!(app.state().bookmark_sync.saved.deletes.len(), 1);
    assert!((app.state().bookmark_sync.saved.deletes[0].remote_time - 70.0).abs() < 1e-6);
}

#[test]
fn pending_mutations_and_opt_in_persist_across_restart_and_account_isolation() {
    let dir = TempDir::new("restart");
    let prefs_path = dir.0.join("prefs.json");

    {
        let mut s = State::default();
        s.attach_prefs_for_test(Prefs::at(&prefs_path));
        s.server_sources
            .push(srv_cfg("srv-1", "http://abs", "alice", "lib-a"));
        s.server_sources
            .push(srv_cfg("srv-2", "http://abs", "bob", "lib-b"));
        let b1 = server_book("srv-1", "shared-id", "Shared Book");
        let b2 = server_book("srv-2", "shared-id", "Shared Book");
        s.source_books.insert("srv-1".into(), vec![b1.clone()]);
        s.source_books.insert("srv-2".into(), vec![b2.clone()]);
        s.rebuild_merged_catalog();
        let mut app = TestApp::phone(s, crate::spec().view);
        app.runtime_mut().update(|s, tx| {
            s.set_bookmark_sync(true, tx);
            s.add_clip(
                "srv-1:shared-id",
                Some("Alice mark".into()),
                "alice note".into(),
                tx,
            );
            s.add_clip(
                "srv-2:shared-id",
                Some("Bob mark".into()),
                "bob note".into(),
                tx,
            );
            s.on_close();
        });
    }

    // Reload from prefs on a fresh State.
    let mut restored = State::default();
    let prefs = Prefs::at(&prefs_path);
    let loaded_settings: Settings = prefs.get("settings").expect("saved settings");
    let storage = Storage::default();
    restored.apply_storage(storage, loaded_settings);
    assert!(restored.bookmark_sync_enabled());
    assert_eq!(restored.bookmarks.len(), 2);
    assert_eq!(
        restored.pending_bookmark_count_for_book("srv-1:shared-id"),
        1
    );
    assert_eq!(
        restored.pending_bookmark_count_for_book("srv-2:shared-id"),
        1
    );

    // Removing srv-1 must drop only srv-1 clips & sync records, leaving srv-2 intact.
    let mut app = TestApp::phone(restored, crate::spec().view);
    app.runtime_mut().update(|s, tx| {
        s.remove_source("srv-1", tx);
    });
    let s = app.state();
    assert_eq!(s.bookmarks.len(), 1);
    assert_eq!(s.bookmarks[0].library_item_id, "srv-2:shared-id");
    assert_eq!(s.bookmark_sync.saved.records.len(), 1);
    assert_eq!(
        s.bookmark_sync
            .saved
            .records
            .values()
            .next()
            .unwrap()
            .source_id,
        "srv-2"
    );
}

#[test]
fn merged_local_and_server_twin_syncs_and_removes_server_cleanly() {
    let mut state = State::default();
    state.onboarding.open = false;
    state.local_sources.push(LocalSourceConfig {
        id: "local-1".into(),
        name: "Local".into(),
        path: "/tmp/nonexistent".into(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    let mut local = server_book("local-1", "x", "Twin Book");
    local.id = "local-book".into();
    local.source_kind = SourceKind::Local;
    local.remote_id = None;
    let remote = server_book("srv-1", "remote-twin", "Twin Book");

    state
        .server_sources
        .push(srv_cfg("srv-1", "http://abs", "alice", "lib-1"));
    state
        .source_books
        .insert("local-1".into(), vec![local.clone()]);
    state.source_books.insert("srv-1".into(), vec![remote]);
    state.rebuild_merged_catalog();
    assert_eq!(state.server_copies["local-book"].id, "srv-1:remote-twin");

    let mut app = TestApp::phone(state, crate::spec().view);
    app.runtime_mut().update(|s, tx| {
        s.set_bookmark_sync(true, tx);
        s.add_clip("local-book", Some("Twin clip".into()), "note".into(), tx);
    });
    assert_eq!(app.state().pending_bookmark_count_for_book("local-book"), 1);
    assert_eq!(
        app.state().server_target_for_book("local-book"),
        Some(("srv-1".into(), "remote-twin".into()))
    );

    // Removing the server source keeps the local clip but drops server sync linkage.
    app.runtime_mut().update(|s, tx| {
        s.remove_source("srv-1", tx);
    });
    assert_eq!(app.state().bookmarks.len(), 1);
    assert!(app.state().bookmark_sync.saved.records.is_empty());
}

#[test]
fn clips_panel_sync_toggle_and_composer_hint_are_accessible_in_english_and_german() {
    for (lang, size) in [
        (LanguageMode::English, (390.0, 844.0)),
        (LanguageMode::German, (320.0, 640.0)),
        (LanguageMode::English, (1280.0, 800.0)),
    ] {
        let mut state = State::default();
        state.onboarding.open = false;
        state.language_mode = lang;
        crate::i18n::sync_locale(lang, &[]);
        let book = server_book("srv-1", "item-1", "Dawn of Starlight");
        state
            .server_sources
            .push(srv_cfg("srv-1", "http://127.0.0.1:9999", "alice", "lib-1"));
        state
            .source_books
            .insert("srv-1".into(), vec![book.clone()]);
        state.rebuild_merged_catalog();
        state.player.load_demo(book, 25.0, false);
        state.open_player();

        let mut app = TestApp::new(size, state, crate::spec().view).scale(1.0);
        app.settle();
        app.runtime_mut().update(|s, tx| {
            s.set_player_panel(PlayerPanel::Bookmarks, tx);
        });
        app.settle();
        app.key("clips-sync-card");
        app.key("clips-sync-toggle");
        app.assert_a11y_guidelines();

        // Toggle opt-in ON and open composer -> sync-now button + privacy hint appear.
        app.tap_key("clips-sync-toggle");
        app.settle();
        assert!(app.state().bookmark_sync_enabled());
        app.key("clips-sync-now");
        app.tap_key("clips-compose-toggle");
        app.settle();
        app.tap_key("clip-title-input");
        app.type_text("Queued mark");
        app.tap_key("save-bookmark");
        app.settle();
        assert_eq!(app.state().bookmarks.len(), 1);
        app.assert_a11y_guidelines();
    }
}

#[test]
fn retry_backoff_and_unauthorized_handling_avoid_duplicate_retries() {
    let mut app = setup_server_state("srv-1", "item-1");
    app.runtime_mut().update(|s, tx| {
        s.network_status = offline_status();
        s.set_bookmark_sync(true, tx);
        s.finish_pull_job("srv-1", Ok(vec![]), tx);
        s.add_clip("srv-1:item-1", Some("Retryable".into()), String::new(), tx);
    });
    let clip_id = app.state().bookmarks[0].id.clone();

    app.runtime_mut().update(|s, tx| {
        s.finish_upsert_job(&clip_id, "srv-1", 1, true, Err(status_error(503)), tx);
    });
    // Backoff blocks immediate retry until due time elapses.
    assert!(app.state().next_bookmark_job().is_none());
    app.runtime_mut().update(|s, _| s.poll_bookmarks(100.0));
    assert!(app.state().next_bookmark_job().is_some());

    // 401 stops retrying immediately without a timer until reconnect (`flush_bookmarks`).
    app.runtime_mut().update(|s, tx| {
        s.finish_upsert_job(&clip_id, "srv-1", 1, true, Err(status_error(401)), tx);
    });
    assert!(app.state().next_bookmark_job().is_none());
    app.runtime_mut().update(|s, _| s.poll_bookmarks(10_000.0));
    assert!(app.state().next_bookmark_job().is_none());
    app.runtime_mut().update(|s, _| s.flush_bookmarks());
    assert!(app.state().next_bookmark_job().is_some());
}

#[test]
fn live_audiobookshelf_two_way_bookmarks() {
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
    let server = std::env::var("OPENAUDIBLE_TEST_SERVER")
        .unwrap_or_else(|_| "http://127.0.0.1:13378".into());
    let username = std::env::var("OPENAUDIBLE_TEST_USERNAME").unwrap_or_else(|_| "dev".into());
    let Some(password) = std::env::var("OPENAUDIBLE_TEST_PASSWORD")
        .ok()
        .filter(|p| !p.is_empty())
    else {
        eprintln!("Set OPENAUDIBLE_TEST_PASSWORD to run live ABS bookmark tests.");
        return;
    };

    pollster::block_on(async {
        // Client 2 (independent ABS client) signs in and locates a book.
        let account2 = Client::new(&server)
            .unwrap()
            .login(&username, &password)
            .await
            .unwrap();
        let client2 = Client::authorized(&account2.session).unwrap();
        let lib = client2
            .fetch_libraries()
            .await
            .unwrap()
            .into_iter()
            .find(|l| {
                l.media_type == "book"
                    && std::env::var("OPENAUDIBLE_TEST_SERVER_LIBRARY")
                        .ok()
                        .is_none_or(|wanted| l.name == wanted)
            })
            .expect("audiobook library");
        let remote_books = client2.fetch_library_items(&lib.id).await.unwrap();
        let target = remote_books[0].clone();
        let item_id = target
            .remote_id
            .clone()
            .unwrap_or_else(|| target.id.clone());

        // Clean any leftover bookmarks on the test item first.
        for b in client2.fetch_bookmarks().await.unwrap() {
            if b.library_item_id == item_id {
                let _ = client2.delete_bookmark(&item_id, b.time).await;
            }
        }

        // Client 1 runs with real AppHandle + Prefs, initially disabled.
        let dir = TempDir::new("live");
        let prefs_path = dir.0.join("client1.json");
        let mut s1 = State::default();
        s1.attach_prefs_for_test(Prefs::at(&prefs_path));
        s1.onboarding.open = false;
        let srv_id = s1.add_server_source_from_catalog(
            "QA ABS".into(),
            account2,
            lib.clone(),
            remote_books.clone(),
        );
        let book_key = format!("{srv_id}:{item_id}");
        let mut app = TestApp::phone(s1, crate::spec().view);
        app.settle();

        async fn drive(app: &mut TestApp<State>, client: &Client) {
            while let Some((_sid, job)) = app.state().next_bookmark_job() {
                match job {
                    SyncJob::Delete(del) => {
                        let res = client
                            .delete_bookmark(&del.remote_item_id, del.remote_time)
                            .await;
                        app.runtime_mut()
                            .update(|s, tx| s.finish_delete_job(&del, res, tx));
                    }
                    SyncJob::Pull(sid) => {
                        let res = client.fetch_bookmarks().await;
                        app.runtime_mut()
                            .update(|s, tx| s.finish_pull_job(&sid, res, tx));
                    }
                    SyncJob::Upsert {
                        clip_id,
                        record,
                        time,
                        title,
                    } => {
                        let was_create = record.remote_time.is_none();
                        let send_time = record.remote_time.unwrap_or(time);
                        let res = if was_create {
                            client
                                .create_bookmark(&record.remote_item_id, send_time, &title)
                                .await
                        } else {
                            client
                                .update_bookmark(&record.remote_item_id, send_time, &title)
                                .await
                        };
                        app.runtime_mut().update(|s, tx| {
                            s.finish_upsert_job(
                                &clip_id,
                                &record.source_id,
                                record.seq,
                                was_create,
                                res,
                                tx,
                            );
                        });
                    }
                }
            }
        }

        // 1. Disabled: local clip must NOT upload to ABS.
        let bk = book_key.clone();
        app.runtime_mut().update(move |s, tx| {
            let b = s.book(&bk).unwrap().clone();
            s.player.load_demo(b, 14.25, false);
            s.player.seek(14.25);
            s.add_clip(&bk, Some("Offline PreOpt".into()), "private pre".into(), tx);
        });
        drive(&mut app, &client2).await;
        assert!(
            client2
                .fetch_bookmarks()
                .await
                .unwrap()
                .iter()
                .all(|b| b.library_item_id != item_id),
            "no uploads allowed while bookmark sync is disabled"
        );

        // 2. Client 2 creates a bookmark online; Client 1 opts in and reconciles.
        client2
            .create_bookmark(&item_id, 33.5, "Client 2 mark")
            .await
            .unwrap();
        app.runtime_mut().update(|s, tx| {
            s.set_bookmark_sync(true, tx);
        });
        drive(&mut app, &client2).await;

        let server_marks = client2.fetch_bookmarks().await.unwrap();
        assert!(
            server_marks.iter().any(|b| b.library_item_id == item_id
                && b.title == "Offline PreOpt"
                && (b.time - 14.25).abs() < 1e-4),
            "server should receive Client 1's clip: {server_marks:?}"
        );
        assert!(
            app.state()
                .bookmarks
                .iter()
                .any(|b| b.title == "Client 2 mark" && (b.time - 33.5).abs() < 1e-4)
        );

        // 3. Client 2 renames Client 1's mark on server; Client 1 pulls via authorize() + apply_server_catalog
        //    and preserves its private note.
        client2
            .update_bookmark(&item_id, 14.25, "Renamed on Server")
            .await
            .unwrap();
        let refreshed_account = client2.authorize().await.unwrap();
        let sid_clone = srv_id.clone();
        let lib_clone = lib.clone();
        let books_clone = remote_books.clone();
        app.runtime_mut().update(move |s, _| {
            s.apply_server_catalog(
                &sid_clone,
                crate::state::sources::ServerCatalog {
                    account: refreshed_account,
                    library: lib_clone,
                    books: books_clone,
                    podcasts: vec![],
                },
            );
        });
        drive(&mut app, &client2).await;
        let renamed_id = {
            let s = app.state();
            let renamed = s
                .bookmarks
                .iter()
                .find(|b| b.title == "Renamed on Server")
                .expect("renamed clip");
            assert_eq!(renamed.note, "private pre");
            renamed.id.clone()
        };

        // 4. Client 1 renames Client 2's mark locally, then deletes it; verify server updates and deletes.
        let c2_local_id = app
            .state()
            .bookmarks
            .iter()
            .find(|b| b.title == "Client 2 mark")
            .unwrap()
            .id
            .clone();
        app.runtime_mut().update(|s, tx| {
            s.update_clip(
                &c2_local_id,
                Some("Edited locally".into()),
                String::new(),
                tx,
            );
        });
        drive(&mut app, &client2).await;
        assert!(
            client2
                .fetch_bookmarks()
                .await
                .unwrap()
                .iter()
                .any(|b| b.library_item_id == item_id && b.title == "Edited locally")
        );

        app.runtime_mut().update(|s, tx| {
            s.delete_clip(&c2_local_id, tx);
        });
        // Also simulate a refresh before DELETE lands -> deleted clip must not reappear!
        let mid_account = client2.authorize().await.unwrap();
        let sid_clone = srv_id.clone();
        let lib_clone = lib.clone();
        let books_clone = remote_books.clone();
        app.runtime_mut().update(move |s, _| {
            s.apply_server_catalog(
                &sid_clone,
                crate::state::sources::ServerCatalog {
                    account: mid_account,
                    library: lib_clone,
                    books: books_clone,
                    podcasts: vec![],
                },
            );
        });
        assert!(!app.state().bookmarks.iter().any(|b| b.id == c2_local_id));
        drive(&mut app, &client2).await;
        let after_del = client2.fetch_bookmarks().await.unwrap();
        assert!(
            !after_del
                .iter()
                .any(|b| b.library_item_id == item_id && (b.time - 33.5).abs() < 1e-4),
            "deleted mark must be removed on ABS: {after_del:?}"
        );

        // 5. Client 2 deletes the remaining mark (which has private note "private pre" on Client 1).
        client2.delete_bookmark(&item_id, 14.25).await.unwrap();
        app.runtime_mut().update(|s, _| {
            s.sync_bookmarks_for_book(&book_key);
        });
        drive(&mut app, &client2).await;
        let kept = app
            .state()
            .bookmarks
            .iter()
            .find(|b| b.id == renamed_id)
            .expect("private note clip must survive server deletion");
        assert_eq!(kept.note, "private pre");
        assert_eq!(
            app.state().clip_sync_badge(&renamed_id),
            Some(ClipSyncBadge::LocalOnly)
        );
        assert!(
            client2
                .fetch_bookmarks()
                .await
                .unwrap()
                .iter()
                .all(|b| b.library_item_id != item_id),
            "detached private-note clip must not re-upload to ABS"
        );
    });
}
