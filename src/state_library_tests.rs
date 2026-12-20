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
