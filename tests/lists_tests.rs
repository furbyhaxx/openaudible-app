use open_audible::model::{CollectionKind, Route};
use open_audible::state::ActiveDialog;
use open_audible::{State, spec};

use hobel::App;
use hobel::test::TestApp;

fn running() -> TestApp<State> {
    let mut app = TestApp::from_app(App::new(spec()).init(|| {
        let mut s = State::default();
        s.scene("library");
        s
    }));
    app.settle();
    app
}

fn clip_ids(app: &TestApp<State>, book: &str) -> Vec<String> {
    app.state()
        .bookmarks
        .iter()
        .filter(|mark| mark.library_item_id == book)
        .map(|mark| mark.id.clone())
        .collect()
}

#[test]
fn clips_in_the_same_second_stay_separate_and_edit_in_place() {
    let mut app = running();
    let book = app.state().player.book().unwrap().id.clone();
    let before = clip_ids(&app, &book).len();
    let id = book.clone();
    app.runtime_mut().update(move |s, tx| {
        s.add_clip(&id, Some("First".into()), "one".into(), tx);
        s.add_clip(&id, Some("Second".into()), "two".into(), tx);
    });
    let ids = clip_ids(&app, &book);
    assert_eq!(ids.len(), before + 2);
    let (first, second) = (ids[before].clone(), ids[before + 1].clone());
    assert_ne!(first, second);
    let captured = app
        .state()
        .bookmarks
        .iter()
        .find(|m| m.id == first)
        .unwrap()
        .time;

    app.runtime_mut().update(move |s, tx| {
        s.player.seek(captured + 90.0);
        s.begin_edit_clip(&first);
        assert_eq!(s.clip_title_input.text, "First");
        s.clip_note_input = hobel::TextEdit::new("edited");
        s.save_clip_form(&book_of(s), tx);
    });
    let marks = &app.state().bookmarks;
    let edited = marks
        .iter()
        .find(|m| m.note == "edited")
        .expect("edited clip");
    assert_eq!(edited.title, "First");
    assert_eq!(edited.time, captured, "editing keeps the captured position");
    assert_eq!(marks.iter().filter(|m| m.title == "Second").count(), 1);

    app.runtime_mut()
        .update(move |s, tx| s.delete_clip(&second, tx));
    assert!(app.state().bookmarks.iter().all(|m| m.title != "Second"));
    assert!(app.state().bookmarks.iter().any(|m| m.title == "First"));
}

fn book_of(s: &State) -> String {
    s.player.book().unwrap().id.clone()
}

#[test]
fn list_ids_never_collide_after_create_delete_create() {
    let mut app = running();
    let before = app.state().custom_lists.len();
    for name in ["A", "B"] {
        app.runtime_mut().update(move |s, tx| {
            s.list_name_input = hobel::TextEdit::new(name);
            s.active_dialog = Some(ActiveDialog::NewList(Vec::new()));
            s.create_list(tx);
        });
    }
    let a = app.state().custom_lists[before].id.clone();
    app.runtime_mut().update(move |s, tx| s.delete_list(&a, tx));
    app.runtime_mut().update(|s, tx| {
        s.list_name_input = hobel::TextEdit::new("C");
        s.active_dialog = Some(ActiveDialog::NewList(Vec::new()));
        s.create_list(tx);
    });
    let lists = &app.state().custom_lists;
    let ids: std::collections::HashSet<&str> = lists.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(ids.len(), lists.len(), "{lists:?}");

    let b = lists.iter().find(|l| l.name == "B").unwrap().id.clone();
    let book = app.state().books[0].id.clone();
    app.runtime_mut().update(move |s, tx| {
        s.add_books_to_list(&b, vec![book], tx);
    });
    let lists = &app.state().custom_lists;
    assert_eq!(
        lists.iter().find(|l| l.name == "B").unwrap().book_ids.len(),
        1
    );
    assert!(
        lists
            .iter()
            .find(|l| l.name == "C")
            .unwrap()
            .book_ids
            .is_empty()
    );
}

#[test]
fn creating_a_list_from_a_selection_carries_the_books_in_library_order() {
    let mut app = running();
    let ids: Vec<String> = app
        .state()
        .books
        .iter()
        .take(4)
        .map(|b| b.id.clone())
        .collect();
    let picked = [ids[3].clone(), ids[0].clone(), ids[2].clone()];
    let expected: Vec<String> = app
        .state()
        .filtered_sorted_books()
        .into_iter()
        .map(|i| app.state().books[i].id.clone())
        .filter(|id| picked.contains(id))
        .collect();
    app.runtime_mut().update(move |s, tx| {
        s.select_mode = true;
        for id in &picked {
            s.toggle_book_selected(id);
        }
        s.open_add_selected_to_list();
        let Some(ActiveDialog::AddToList(ids)) = s.active_dialog.clone() else {
            panic!("add-to-list dialog expected");
        };
        s.active_dialog = Some(ActiveDialog::NewList(ids));
        s.list_name_input = hobel::TextEdit::new("Trip");
        s.create_list(tx);
    });
    let state = app.state();
    let list = state
        .custom_lists
        .iter()
        .find(|l| l.name == "Trip")
        .unwrap();
    assert_eq!(list.book_ids, expected);
    assert!(state.selected_books.is_empty() && !state.select_mode);
}

#[test]
fn removing_from_a_list_can_be_undone_in_place() {
    let mut app = running();
    let list = app.state().custom_lists[0].id.clone();
    let before = app.state().custom_lists[0].book_ids.clone();
    assert!(before.len() >= 3);
    let (list_id, gone) = (list.clone(), before[1].clone());
    app.runtime_mut()
        .update(move |s, tx| s.remove_from_list(&list_id, &gone, tx));
    assert_eq!(app.state().custom_lists[0].book_ids.len(), before.len() - 1);
    app.runtime_mut().update(|s, tx| s.undo_list_removal(tx));
    assert_eq!(app.state().custom_lists[0].book_ids, before);

    let kind = CollectionKind::CustomList(list.clone());
    let doomed = before[0].clone();
    app.runtime_mut().update(move |s, tx| {
        s.open_route(Route::Collection(kind.clone()));
        s.select_mode = true;
        s.toggle_book_selected(&doomed);
        s.remove_selected_from_collection(&kind, tx);
    });
    assert_eq!(app.state().custom_lists[0].book_ids, before[1..]);
    assert!(!app.state().select_mode);
}

#[test]
fn bulk_favourites_and_queue_keep_the_selected_order_and_persist() {
    let mut state = State::default();
    state.books = open_audible::model::demo_books().into();
    let mut app = TestApp::phone(state, spec().view);
    let dir = std::env::temp_dir().join(format!("oa-lists-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("prefs.json");
    let ids: Vec<String> = app
        .state()
        .books
        .iter()
        .skip(4)
        .take(3)
        .map(|b| b.id.clone())
        .collect();
    let picked = ids.clone();
    let prefs = path.clone();
    app.runtime_mut().update(move |s, tx| {
        s.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs));
        s.queue.clear();
        s.favorites.clear();
        s.select_mode = true;
        for id in &picked {
            s.toggle_book_selected(id);
        }
        let ordered = s.selected_ids_in_order();
        s.add_to_queue(ordered.clone(), tx);
        s.add_books_to_favorites(ordered, tx);
        s.on_close();
    });
    let expected: Vec<String> = app
        .state()
        .filtered_sorted_books()
        .into_iter()
        .map(|i| app.state().books[i].id.clone())
        .filter(|id| ids.contains(id))
        .collect();
    assert_eq!(app.state().queue, expected);
    assert_eq!(app.state().favorites, expected);
    let raw: serde_json::Value = hobel::prefs::Prefs::at(&path).get("settings").unwrap();
    assert_eq!(raw["favorites"], serde_json::json!(expected));
    assert_eq!(raw["queue"], serde_json::json!(expected));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn collection_counts_separate_unavailable_members() {
    let mut app = running();
    let real = app.state().books[0].id.clone();
    app.runtime_mut().update(move |s, _| {
        s.favorites = vec![real, "paused-source:gone".into()];
    });
    let state = app.state();
    assert_eq!(state.member_counts(&state.favorites), (1, 1));
    assert_eq!(state.books_by_ids(&state.favorites).len(), 1);
    assert!(
        state
            .member_summary(&state.favorites)
            .contains("1 unavailable")
    );
}

#[test]
fn series_detail_links_and_continue_series_keep_reading_order_across_restart() {
    use std::sync::Arc;

    use open_audible::local::{GroupingMode, LocalSourceConfig};
    use open_audible::model::{Book, SeriesEntry, demo_books};
    use open_audible::sources::{LocalProgress, SourceKind};

    let make =
        |id: &str, title: &str, series: &str, entries: Vec<SeriesEntry>, added: u64| -> Book {
            let mut b = demo_books().remove(0);
            b.id = id.into();
            b.source_id = "local-1".into();
            b.source_kind = SourceKind::Local;
            b.title = title.into();
            b.author = "Saga Author".into();
            b.narrator = "Saga Narrator".into();
            b.series = series.into();
            b.series_entries = entries;
            b.genres = vec!["Fantasy".into()];
            b.position = 0.0;
            b.finished = false;
            b.added_at = added;
            b.last_listened_at = 0;
            b
        };

    // Load volumes 10, 2, 1.5, and unnumbered in reverse order, with a book in two series.
    let b_none = make("vol-none", "Side Tale", "Chronicles", Vec::new(), 400);
    let b_10 = make("vol-10", "Book Ten", "Chronicles #10", Vec::new(), 300);
    let b_2 = make("vol-2", "Book Two", "Chronicles #2", Vec::new(), 200);
    let mut b_15 = make(
        "vol-15",
        "Book One Point Five",
        "Chronicles #1.5, Spin-Off #2",
        vec![
            SeriesEntry {
                id: None,
                name: "Chronicles".into(),
                sequence: Some("1.5".into()),
            },
            SeriesEntry {
                id: None,
                name: "Spin-Off".into(),
                sequence: Some("2".into()),
            },
        ],
        100,
    );
    b_15.finished = true;
    b_15.last_listened_at = 8_000;
    let spin_1 = make("spin-1", "Spin Origin", "Spin-Off #1", Vec::new(), 50);

    let dir = std::env::temp_dir().join(format!("oa-series-restart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let prefs_path = dir.join("prefs.json");

    let books_vec = vec![b_none, b_10, b_2, b_15, spin_1];
    let mut state = State::default();
    state.scene("home");
    state.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
    state.local_sources.push(LocalSourceConfig {
        id: "local-1".into(),
        name: "Local".into(),
        path: dir.to_string_lossy().into_owned(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    state.record_local_progress("vol-15", 20520.0, true);
    state.books = Arc::new(books_vec.clone());
    state.open_route(Route::BookDetail("vol-15".into()));

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.assert_a11y_guidelines();

    // Both series links exist on detail and open their respective series in reading order.
    app.tap_key("detail-series-0");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Series("Chronicles".into()))
    );
    let y15 = app.key("book-vol-15").rect[1];
    let y2 = app.key("book-vol-2").rect[1];
    let y10 = app.key("book-vol-10").rect[1];
    let y_none = app.key("book-vol-none").rect[1];
    assert!(
        y15 < y2 && y2 < y10 && y10 < y_none,
        "expected 1.5 < 2 < 10 < unnumbered visually: {y15}, {y2}, {y10}, {y_none}"
    );
    app.assert_a11y_guidelines();

    app.press_back();
    app.settle();
    app.tap_key("detail-series-1");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Series("Spin-Off".into()))
    );
    let ys1 = app.key("book-spin-1").rect[1];
    let ys2 = app.key("book-vol-15").rect[1];
    assert!(ys1 < ys2, "Spin-Off #1 before Spin-Off #2");

    // Flush preferences and verify recommendations and Continue series after a cold restart.
    app.runtime_mut().update(|s, _| s.on_close());
    let saved: serde_json::Value = hobel::prefs::Prefs::at(&prefs_path)
        .get("settings")
        .unwrap();
    let mut restarted = State::default();
    restarted.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
    let restored_progress: std::collections::HashMap<String, LocalProgress> =
        serde_json::from_value(saved["local_progress"].clone()).unwrap();
    assert!(restored_progress.get("vol-15").is_some_and(|p| p.finished));
    restarted.books = Arc::new(books_vec);
    let cont = restarted.continue_series_groups();
    assert_eq!(cont[0].0, "Chronicles");
    let lead = restarted.series_lead_book(&cont[0].1);
    assert_eq!(restarted.books[lead].id, "vol-2");
    let recs: Vec<&str> = restarted
        .recommended_next()
        .into_iter()
        .map(|b| b.id.as_str())
        .collect();
    assert_eq!(recs, ["vol-2", "vol-10", "vol-none", "spin-1"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multi_contributor_links_narrator_index_and_unknown_genre_work_across_views() {
    use std::sync::Arc;

    use open_audible::model::{Book, demo_books};

    let make = |id: &str, author: &str, narrator: &str, genres: Vec<&str>| -> Book {
        let mut b = demo_books().remove(0);
        b.id = id.into();
        b.title = format!("Title {id}");
        b.author = author.into();
        b.narrator = narrator.into();
        b.authors.clear();
        b.narrators.clear();
        b.series.clear();
        b.series_entries.clear();
        b.genres = genres.into_iter().map(str::to_owned).collect();
        b
    };

    let mut state = State::default();
    state.scene("library");
    state.books = Arc::new(vec![
        make("b-ab", "A, B", "N1, N2", vec!["Mystery"]),
        make("b-a", "A", "N1", vec![]),
        make("b-rep", "A, A", "N2, N2", vec!["Mystery", "Mystery"]),
        make("b-prefix", "A Jr", "N10", vec![]),
    ]);
    state.open_route(Route::BookDetail("b-ab".into()));

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.assert_a11y_guidelines();

    // Individual author link A finds b-ab, b-a, b-rep, and NOT b-prefix ("A Jr").
    app.tap_key("detail-author-link");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Author("A".into()))
    );
    assert!(app.find_key("book-b-ab").is_some());
    assert!(app.find_key("book-b-a").is_some());
    assert!(app.find_key("book-b-rep").is_some());
    assert!(app.find_key("book-b-prefix").is_none());

    // Second individual author link B finds only b-ab.
    app.press_back();
    app.settle();
    app.tap_key("detail-author-link-1");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Author("B".into()))
    );
    assert!(app.find_key("book-b-ab").is_some());
    assert!(app.find_key("book-b-a").is_none());

    // Multi-narrator links N1 and N2 each return their exact books.
    app.press_back();
    app.settle();
    app.tap_key("detail-narrator-link");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Narrator("N1".into()))
    );
    assert!(app.find_key("book-b-ab").is_some());
    assert!(app.find_key("book-b-a").is_some());
    assert!(app.find_key("book-b-prefix").is_none());

    app.press_back();
    app.settle();
    app.tap_key("detail-narrator-link-1");
    app.settle();
    assert_eq!(
        app.state().nav.active_stack().current(),
        &Route::Collection(CollectionKind::Narrator("N2".into()))
    );
    assert!(app.find_key("book-b-ab").is_some());
    assert!(app.find_key("book-b-rep").is_some());

    // Navigate via Library -> Lists -> Narrators index and toggle cards/rows.
    app.tap_key("Library");
    app.settle();
    app.tap_key("subtab-Lists");
    app.settle();
    app.tap_key("list-narrators");
    app.settle();
    assert_eq!(app.state().nav.active_stack().current(), &Route::Narrators);
    app.assert_a11y_guidelines();
    app.tap_key("toggle-narrators-cards");
    app.settle();
    assert!(app.state().narrator_cards);
    app.key("browse-group-cards");
    app.press_back();
    app.settle();

    // Genres index shows Unknown genre (never Audiobooks) and opens exact empty-genre books.
    app.tap_key("subtab-Listen");
    app.settle();
    for _ in 0..12 {
        if app
            .find_key("deep-narrators")
            .is_some_and(|e| e.visible[3] >= e.rect[3])
        {
            break;
        }
        app.drag((195.0, 600.0), (195.0, 300.0), 40);
        app.settle();
    }
    app.tap_key("deep-narrators");
    app.settle();
    assert_eq!(app.state().nav.active_stack().current(), &Route::Narrators);
    app.press_back();
    app.settle();
    app.tap_key("subtab-Lists");
    app.settle();
    app.tap_key("list-genres");
    app.settle();
    assert_eq!(app.state().nav.active_stack().current(), &Route::Genres);
    assert!(app.find_key("group-row-Unknown genre").is_some());
    assert!(app.find_key("group-row-Audiobooks").is_none());
    app.tap_key("group-row-Unknown genre");
    app.settle();
    assert!(app.find_key("book-b-a").is_some());
    assert!(app.find_key("book-b-prefix").is_some());
    assert!(app.find_key("book-b-ab").is_none());

    let de: serde_json::Value =
        serde_json::from_str(include_str!("../i18n/app/de.json")).expect("parse de.json");
    assert_eq!(de["browse.unknown_genre"], "Unbekanntes Genre");
    assert_eq!(de["library.narrators"], "Sprecher");
    assert_eq!(de["count.narrators.other"], "{{count}} Sprecher");
}
