use super::super::storage::{Settings, Storage};
use super::State;

fn settings(json: &str) -> Settings {
    serde_json::from_str(json).expect("legacy settings")
}

#[test]
fn colliding_legacy_lists_keep_both_memberships_with_distinct_ids() {
    let saved = settings(
        r#"{"custom_lists":[
            {"id":"list-8","name":"A","book_ids":["x","y"]},
            {"id":"list-8","name":"B","book_ids":["z"]},
            {"id":"","name":"C","book_ids":[]}]}"#,
    );
    let mut state = State::default();
    state.apply_storage(Storage::default(), saved);
    let lists = &state.custom_lists;
    assert_eq!(lists[0].id, "list-8");
    assert_eq!(lists[0].book_ids, ["x", "y"]);
    assert_eq!(lists[1].book_ids, ["z"]);
    let ids: std::collections::HashSet<_> = lists.iter().map(|l| &l.id).collect();
    assert_eq!(ids.len(), 3);
    let mut again = State::default();
    again.apply_storage(Storage::default(), settings(
        r#"{"custom_lists":[{"id":"list-8","name":"A","book_ids":["x","y"]},{"id":"list-8","name":"B","book_ids":["z"]},{"id":"","name":"C","book_ids":[]}]}"#,
    ));
    assert_eq!(
        again
            .custom_lists
            .iter()
            .map(|l| l.id.clone())
            .collect::<Vec<_>>(),
        lists.iter().map(|l| l.id.clone()).collect::<Vec<_>>(),
        "repair is deterministic until it is saved"
    );
}

#[test]
fn legacy_clips_without_ids_get_distinct_ids_even_within_one_second() {
    let saved = settings(
        r#"{"local_bookmarks":[
            {"libraryItemId":"b","time":10.2,"title":"a","note":""},
            {"libraryItemId":"b","time":10.7,"title":"c","note":""}]}"#,
    );
    let mut state = State::default();
    state.apply_storage(Storage::default(), saved);
    let marks = state.storage.local_bookmarks.clone();
    assert!(!marks[0].id.is_empty() && marks[0].id != marks[1].id);
    let fresh = state.alloc_id("clip");
    assert!(marks.iter().all(|m| m.id != fresh));
}

#[test]
fn series_order_handles_reverse_load_fractions_unnumbered_and_dual_series() {
    use std::sync::Arc;

    use crate::model::{Book, SeriesEntry, demo_books};
    use crate::sources::SourceKind;

    let make =
        |id: &str, title: &str, series: &str, entries: Vec<SeriesEntry>, added_at: u64| -> Book {
            let mut b = demo_books().remove(0);
            b.id = id.into();
            b.source_id = "srv-1".into();
            b.source_kind = SourceKind::Server;
            b.title = title.into();
            b.author = "Writer".into();
            b.narrator = "Reader".into();
            b.authors.clear();
            b.narrators.clear();
            b.series = series.into();
            b.series_entries = entries;
            b.genres.clear();
            b.position = 0.0;
            b.finished = false;
            b.added_at = added_at;
            b.last_listened_at = 0;
            b
        };

    // Loaded in reverse order: unnumbered, 10, 2, 1.5, plus a dual-series book and unrelated newer book.
    let mut unrelated = make("other", "Unrelated New", "", Vec::new(), 999);
    unrelated.added_at = 999;
    let unnumbered = make("s-none", "Side Story", "Saga", Vec::new(), 500);
    let v10 = make("s-10", "Finale", "Saga #10", Vec::new(), 400);
    let v2 = make("s-2", "Sequel", "Saga #2", Vec::new(), 300);
    let mut v15 = make(
        "s-15",
        "Interlude",
        "Saga #1.5, Crossovers #10",
        vec![
            SeriesEntry {
                id: Some("ser-saga".into()),
                name: "Saga".into(),
                sequence: Some("1.5".into()),
            },
            SeriesEntry {
                id: Some("ser-cross".into()),
                name: "Crossovers".into(),
                sequence: Some("10".into()),
            },
        ],
        200,
    );
    v15.finished = true;
    v15.last_listened_at = 5_000;
    let cross_1 = make("c-1", "Crossover Origin", "Crossovers #1", Vec::new(), 100);

    let mut state = State::default();
    state.books = Arc::new(vec![unrelated, unnumbered, v10, v2, v15, cross_1]);

    let saga_ids: Vec<&str> = state
        .series_books("Saga")
        .into_iter()
        .map(|i| state.books[i].id.as_str())
        .collect();
    assert_eq!(saga_ids, ["s-15", "s-2", "s-10", "s-none"]);

    let cross_ids: Vec<&str> = state
        .series_books("Crossovers")
        .into_iter()
        .map(|i| state.books[i].id.as_str())
        .collect();
    assert_eq!(cross_ids, ["c-1", "s-15"]);

    let groups = state.series_groups();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].0, "Crossovers");
    assert_eq!(groups[1].0, "Saga");
    let saga_group_ids: Vec<&str> = groups[1]
        .1
        .iter()
        .map(|&i| state.books[i].id.as_str())
        .collect();
    assert_eq!(saga_group_ids, ["s-15", "s-2", "s-10", "s-none"]);

    // Continue series picks s-2 (first unfinished after finished s-15) and ranks Saga first.
    let cont = state.continue_series_groups();
    assert_eq!(cont[0].0, "Saga");
    let lead = state.series_lead_book(&cont[0].1);
    assert_eq!(state.books[lead].id, "s-2");

    // Recommended Next ranks next unfinished in reading order ahead of unrelated newer books.
    let rec_ids: Vec<&str> = state
        .recommended_next()
        .into_iter()
        .map(|b| b.id.as_str())
        .collect();
    assert_eq!(rec_ids, ["s-2", "s-10", "s-none", "c-1", "other"]);

    // When s-15 is the active player book (dual series), both Saga next (s-2, s-10, s-none)
    // and Crossovers remaining (c-1) rank ahead of unrelated books.
    state.player.load_demo(state.books[4].clone(), 0.0, false);
    let active_rec_ids: Vec<&str> = state
        .recommended_next()
        .into_iter()
        .map(|b| b.id.as_str())
        .collect();
    assert_eq!(active_rec_ids, ["s-2", "s-10", "s-none", "c-1", "other"]);
}

#[test]
fn individual_authors_narrators_and_unknown_genre_match_online_and_offline_fallback() {
    use std::sync::Arc;

    use crate::model::{Book, Contributor, demo_books};
    use crate::sources::SourceKind;

    let make = |id: &str,
                author: &str,
                authors: Vec<Contributor>,
                narrator: &str,
                narrators: Vec<Contributor>,
                genres: Vec<&str>,
                kind: SourceKind|
     -> Book {
        let mut b = demo_books().remove(0);
        b.id = id.into();
        b.source_id = "src".into();
        b.source_kind = kind;
        b.title = id.into();
        b.author = author.into();
        b.authors = authors;
        b.narrator = narrator.into();
        b.narrators = narrators;
        b.series.clear();
        b.series_entries.clear();
        b.genres = genres.into_iter().map(str::to_owned).collect();
        b
    };

    let a_with_b = make(
        "ab",
        "Alice, Bob",
        vec![
            Contributor {
                id: Some("id-a".into()),
                name: "Alice".into(),
            },
            Contributor {
                id: Some("id-b".into()),
                name: "Bob".into(),
            },
        ],
        "N1, N2",
        vec![
            Contributor {
                id: Some("n-1".into()),
                name: "N1".into(),
            },
            Contributor {
                id: Some("n-2".into()),
                name: "N2".into(),
            },
        ],
        vec![],
        SourceKind::Server,
    );
    let a_alone = make(
        "a-only",
        "Alice",
        vec![Contributor {
            id: Some("id-a".into()),
            name: "Alice".into(),
        }],
        "N1",
        vec![Contributor {
            id: Some("n-1".into()),
            name: "N1".into(),
        }],
        vec!["Mystery", "Mystery"],
        SourceKind::Local,
    );
    let repeated = make(
        "dup",
        "Alice, Alice",
        Vec::new(),
        "N2, N2",
        Vec::new(),
        vec!["Mystery"],
        SourceKind::Local,
    );
    let prefix_other = make(
        "ab-one",
        "Alice B",
        Vec::new(),
        "N10",
        Vec::new(),
        vec![],
        SourceKind::Server,
    );

    let mut online = State::default();
    online.books = Arc::new(vec![
        a_with_b.clone(),
        a_alone.clone(),
        repeated.clone(),
        prefix_other.clone(),
    ]);

    let authors: Vec<(String, usize)> = online
        .author_groups()
        .into_iter()
        .map(|(n, idxs)| (n, idxs.len()))
        .collect();
    assert_eq!(
        authors,
        vec![
            ("Alice".into(), 3),
            ("Alice B".into(), 1),
            ("Bob".into(), 1),
        ]
    );
    let alice_ids: Vec<&str> = online
        .author_books("Alice")
        .into_iter()
        .map(|i| online.books[i].id.as_str())
        .collect();
    assert_eq!(alice_ids, ["ab", "a-only", "dup"]);
    let bob_ids: Vec<&str> = online
        .author_books("Bob")
        .into_iter()
        .map(|i| online.books[i].id.as_str())
        .collect();
    assert_eq!(bob_ids, ["ab"]);

    let narrators: Vec<(String, usize)> = online
        .narrator_groups()
        .into_iter()
        .map(|(n, idxs)| (n, idxs.len()))
        .collect();
    assert_eq!(
        narrators,
        vec![("N1".into(), 2), ("N10".into(), 1), ("N2".into(), 2),]
    );
    let n2_ids: Vec<&str> = online
        .narrator_books("N2")
        .into_iter()
        .map(|i| online.books[i].id.as_str())
        .collect();
    assert_eq!(n2_ids, ["ab", "dup"]);

    let genres: Vec<(String, usize)> = online
        .genre_groups()
        .into_iter()
        .map(|(n, idxs)| (n, idxs.len()))
        .collect();
    assert_eq!(
        genres,
        vec![
            ("Mystery".into(), 2),
            (crate::t!("browse.unknown_genre").to_owned(), 2),
        ]
    );
    assert_ne!(genres[1].0, "Audiobooks");
    let unknown_ids: Vec<&str> = online
        .genre_books(&genres[1].0)
        .into_iter()
        .map(|i| online.books[i].id.as_str())
        .collect();
    assert_eq!(unknown_ids, ["ab", "ab-one"]);

    // Offline/string fallback agrees completely with structured arrays.
    let mut offline = State::default();
    let mut fallback_books = (*online.books).clone();
    for b in &mut fallback_books {
        b.authors.clear();
        b.narrators.clear();
    }
    offline.books = Arc::new(fallback_books);
    assert_eq!(offline.author_groups(), online.author_groups());
    assert_eq!(offline.narrator_groups(), online.narrator_groups());
    assert_eq!(offline.genre_groups(), online.genre_groups());
    assert_eq!(offline.author_books("Alice"), online.author_books("Alice"));
    assert_eq!(offline.narrator_books("N1"), online.narrator_books("N1"));
}
