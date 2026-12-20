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
