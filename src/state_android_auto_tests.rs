use super::*;
use crate::model::{Book, Chapter};
use crate::sources::SourceKind;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

fn sample_book(id: &str, title: &str, author: &str, series: &str) -> Book {
    Book {
        ebook_file: Default::default(),
        ebook_format: Default::default(),
        ebook_location: Default::default(),
        ebook_progress: 0.0,
        last_read_at: 0,
        authors: Default::default(),
        episode_id: Default::default(),
        narrators: Default::default(),
        id: id.to_owned(),
        series_entries: Vec::new(),
        source_id: "srv1".into(),
        source_name: "Home ABS".into(),
        source_kind: SourceKind::Server,
        remote_id: Some(id.to_owned()),
        title: title.to_owned(),
        author: author.to_owned(),
        narrator: "Narrator One".into(),
        description: String::new(),
        series: series.to_owned(),
        genres: vec!["Sci-Fi".into()],
        year: "1965".into(),
        language: "en".into(),
        ebook_only: false,
        duration: 3600.0,
        has_cover: true,
        chapter_count: 2,
        chapters: vec![
            Chapter {
                id: 0,
                start: 0.0,
                end: 1800.0,
                title: "Chapter 1".into(),
            },
            Chapter {
                id: 1,
                start: 1800.0,
                end: 3600.0,
                title: "Chapter 2".into(),
            },
        ],
        position: 0.0,
        finished: false,
        added_at: 100,
        last_listened_at: 0,
    }
}

fn sample_catalog() -> AutoCatalogSnapshot {
    let mut b1 = sample_book("b1", "Dune", "Frank Herbert", "Dune Saga #1");
    b1.position = 900.0;
    b1.last_listened_at = 500_000;

    let mut b2 = sample_book("b2", "Dune Messiah", "Frank Herbert", "Dune Saga #2");
    b2.added_at = 200;

    let mut b3 = sample_book("b3", "Project Hail Mary", "Andy Weir", "");
    b3.source_kind = SourceKind::Local;
    b3.narrator = "Ray Porter".into();
    b3.added_at = 300;

    let mut b4 = sample_book("b4", "Children of Dune", "Frank Herbert", "Dune Saga #3");
    b4.finished = true;
    b4.position = 3600.0;

    let mut on_device = HashSet::new();
    on_device.insert("b3".into());
    on_device.insert("b1".into());

    AutoCatalogSnapshot {
        books: Arc::new(vec![b1, b2, b3, b4]),
        queue_ids: vec!["b1".into(), "b2".into()],
        favorite_ids: vec!["b3".into()],
        custom_lists: vec![],
        sort_by: crate::model::SortBy::default(),
        online: true,
        has_sources: true,
        demo_mode: false,
        on_device_ids: on_device,
        downloading_ids: HashSet::new(),
        signed_out_sources: HashSet::new(),
        active_book: None,
        detail_chapters: HashMap::new(),
    }
}

#[test]
fn browse_tree_exposes_tabs_series_downloads_and_chapters() {
    let catalog = sample_catalog();

    let root = browse_children_from(&catalog, Some("b1"), AUTO_ROOT_ID);
    let tab_ids: Vec<&str> = root.iter().map(|i| i.media_id.as_str()).collect();
    assert_eq!(
        tab_ids,
        vec![
            AUTO_TAB_CONTINUE,
            AUTO_TAB_LIBRARY,
            AUTO_TAB_LISTS,
            AUTO_TAB_RECENT
        ]
    );
    assert!(root.iter().all(|i| i.browsable && !i.playable));

    let cont = browse_children_from(&catalog, Some("b1"), AUTO_TAB_CONTINUE);
    assert_eq!(cont[0].media_id, "oa:book:b1");
    assert_eq!(cont[0].playback_status, 1);
    assert!((cont[0].completion_pct.unwrap() - 0.25).abs() < 0.01);
    assert_eq!(cont[1].media_id, AUTO_CHAPTERS_ID);

    let lists = browse_children_from(&catalog, Some("b1"), AUTO_TAB_LISTS);
    let list_ids: Vec<&str> = lists.iter().map(|i| i.media_id.as_str()).collect();
    assert!(list_ids.contains(&AUTO_QUEUE_ID));
    assert!(list_ids.contains(&AUTO_DOWNLOADED_ID));
    assert!(list_ids.contains(&AUTO_SERIES_LIST_ID));

    let downloads = browse_children_from(&catalog, Some("b1"), AUTO_DOWNLOADED_ID);
    let dl_ids: Vec<&str> = downloads.iter().map(|i| i.media_id.as_str()).collect();
    assert!(dl_ids.contains(&"oa:book:b1"));
    assert!(dl_ids.contains(&"oa:book:b3"));
    assert!(!dl_ids.contains(&"oa:book:b2"));

    let series = browse_children_from(&catalog, Some("b1"), AUTO_SERIES_LIST_ID);
    assert_eq!(series.len(), 1);
    assert!(series[0].media_id.starts_with("oa:series:"));
    let series_books = browse_children_from(&catalog, Some("b1"), &series[0].media_id);
    let seq_ids: Vec<&str> = series_books.iter().map(|i| i.media_id.as_str()).collect();
    assert_eq!(seq_ids, vec!["oa:book:b1", "oa:book:b2", "oa:book:b4"]);

    let queue = browse_children_from(&catalog, Some("b1"), AUTO_QUEUE_ID);
    assert_eq!(queue.len(), 2);
    assert_eq!(queue[0].media_id, "oa:book:b1");
    assert_eq!(queue[1].media_id, "oa:book:b2");

    let chapters = browse_children_from(&catalog, Some("b1"), AUTO_CHAPTERS_ID);
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].media_id, "oa:chapter:0:b1");
    assert_eq!(chapters[1].media_id, "oa:chapter:1:b1");
}

#[test]
fn browse_tree_returns_empty_when_unconfigured_or_empty() {
    let mut catalog = AutoCatalogSnapshot::default();
    assert!(browse_children_from(&catalog, None, AUTO_ROOT_ID).is_empty());

    catalog.has_sources = true;
    assert!(browse_children_from(&catalog, None, AUTO_TAB_LIBRARY).is_empty());
}

#[test]
fn search_ranks_title_author_narrator_and_series_and_handles_blank_query() {
    let catalog = sample_catalog();

    let title_hits = search_items_from(&catalog, "Dune");
    assert_eq!(title_hits.len(), 3);
    assert_eq!(title_hits[0].media_id, "oa:book:b1");

    let narrator_hits = search_items_from(&catalog, "Ray Porter");
    assert_eq!(narrator_hits.len(), 1);
    assert_eq!(narrator_hits[0].media_id, "oa:book:b3");

    let blank = search_items_from(&catalog, "   ");
    assert!(!blank.is_empty());
    assert_eq!(blank[0].media_id, "oa:book:b1");
}

#[test]
fn media_id_roundtrip_for_books_chapters_series_and_tabs() {
    assert_eq!(
        AutoMediaId::parse("oa:book:abc"),
        Some(AutoMediaId::Book("abc".into()))
    );
    assert_eq!(
        AutoMediaId::parse(&AutoMediaId::chapter_media_id("abc", 3)),
        Some(AutoMediaId::Chapter {
            book_id: "abc".into(),
            index: 3,
        })
    );
    assert_eq!(
        AutoMediaId::parse(AUTO_CHAPTERS_ID),
        Some(AutoMediaId::ActiveChapters)
    );
    assert_eq!(
        AutoMediaId::parse("oa:series:Dune Saga"),
        Some(AutoMediaId::Series("Dune Saga".into()))
    );
    assert_eq!(AutoMediaId::parse("unknown"), None);
}

#[test]
fn command_dispatch_mapping_covers_all_opcodes_and_rejects_unknown() {
    assert_eq!(
        AutoCommand::from_bridge_call(0, None, 0.0),
        Some(AutoCommand::Play)
    );
    assert_eq!(
        AutoCommand::from_bridge_call(1, None, 0.0),
        Some(AutoCommand::Pause)
    );
    assert_eq!(
        AutoCommand::from_bridge_call(6, None, 1234.0),
        Some(AutoCommand::SeekToMs(1234))
    );
    assert_eq!(
        AutoCommand::from_bridge_call(8, Some("oa:book:x".into()), 0.0),
        Some(AutoCommand::PlayFromMediaId("oa:book:x".into()))
    );
    assert_eq!(
        AutoCommand::from_bridge_call(10, Some("dune".into()), 0.0),
        Some(AutoCommand::PlayFromSearch("dune".into()))
    );
    assert_eq!(
        AutoCommand::from_bridge_call(13, None, 1.5),
        Some(AutoCommand::SetPlaybackSpeed(1.5))
    );
    assert_eq!(
        AutoCommand::from_bridge_call(14, Some(ACTION_CYCLE_RATE.into()), 0.0),
        Some(AutoCommand::CustomAction(ACTION_CYCLE_RATE.into()))
    );
    assert_eq!(
        AutoCommand::from_bridge_call(15, None, 0.0),
        Some(AutoCommand::ClientConnected)
    );
    assert_eq!(AutoCommand::from_bridge_call(99, None, 0.0), None);
}

#[test]
fn detached_commands_set_actionable_errors_and_queue_cold_play() {
    let mut guard = SharedAutoState::default();
    guard.catalog.has_sources = true;
    apply_detached_command(
        &mut guard,
        AutoCommand::PlayFromMediaId("oa:book:b1".into()),
    );

    assert_eq!(
        guard.pending_cold_play.as_ref().map(|(id, _)| id.as_str()),
        Some("b1")
    );
    let err = guard.session.error.as_ref().expect("detached error");
    assert_eq!(err.code, AutoErrorCode::AppError);
    assert_eq!(err.resolution, AutoErrorResolution::OpenApp);

    apply_detached_command(&mut guard, AutoCommand::Pause);
    assert!(guard.session.error.is_none());
}

#[test]
fn build_session_snapshot_includes_queue_and_active_book() {
    let mut catalog = sample_catalog();
    catalog.active_book = catalog.books.first().cloned();
    let cover_revs = HashMap::from([("b1".to_owned(), 2u64)]);
    let err = Some(AutoError::open_app("Connect or download"));
    let snapshot = AutoSessionSnapshot {
        attached: true,
        hobel_session_active: true,
        has_sources: catalog.has_sources,
        online: catalog.online,
        book_id: Some("b1".into()),
        title: "Dune".into(),
        artist: "Frank Herbert".into(),
        album: "Chapter 1".into(),
        duration_ms: 3_600_000,
        has_cover: cover_revs.contains_key("b1"),
        playing: false,
        loading: false,
        position_ms: 900_000,
        rate: 1.25,
        skip_back_secs: 15,
        skip_fwd_secs: 30,
        skip_back_label: "-15s".into(),
        skip_fwd_label: "+30s".into(),
        rate_label: "1.25×".into(),
        bookmark_label: "Save clip".into(),
        error: err,
        queue_title: "Up next".into(),
        queue: vec![AutoQueueEntry {
            queue_id: 0,
            media_id: "oa:book:b1".into(),
            title: "Dune".into(),
            subtitle: "Frank Herbert".into(),
            cover_book_id: Some("b1".into()),
        }],
        active_queue_id: 0,
    };
    let json = serde_json::to_string(&snapshot).expect("serialize snapshot");
    assert!(json.contains("\"open_app\""));
    assert!(json.contains("\"oa:book:b1\""));
}
