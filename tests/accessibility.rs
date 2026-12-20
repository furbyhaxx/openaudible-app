use std::collections::HashMap;

use hobel::test::TestApp;
use open_audible::{State, spec};
use serde_json::Value;

fn app(scene: &str) -> TestApp<State> {
    let mut state = State::default();
    state.scene(scene);
    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app
}

fn nodes(app: &TestApp<State>) -> HashMap<String, Value> {
    fn walk(node: &Value, out: &mut HashMap<String, Value>) {
        if let Some(key) = node.get("key").and_then(Value::as_str) {
            out.insert(key.to_owned(), node.clone());
        }
        for child in node
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            walk(child, out);
        }
    }
    let mut out = HashMap::new();
    walk(&app.runtime().accessibility_json(), &mut out);
    out
}

fn field<'a>(nodes: &'a HashMap<String, Value>, key: &str, name: &str) -> Option<&'a str> {
    nodes.get(key)?.get(name)?.as_str()
}

#[test]
fn a_covered_route_is_not_reachable_through_assistive_technology() {
    let mut app = app("detail");
    let tree = nodes(&app);
    assert!(
        tree.contains_key("detail-play"),
        "the visible route is exposed"
    );
    for covered in ["book-lantern", "row-play-lantern", "book-menu-lantern"] {
        assert!(
            !tree.contains_key(covered),
            "{covered} sits under the book page"
        );
    }

    app.press_back();
    app.settle();
    let tree = nodes(&app);
    assert!(
        tree.contains_key("book-lantern"),
        "returning to the list exposes its rows again"
    );
    assert!(!tree.contains_key("detail-play"));
}

#[test]
fn overlays_hide_the_page_behind_them() {
    for (scene, key) in [("now-playing", "now-play"), ("sort-sheet", "sort-opt-0")] {
        let tree = nodes(&app(scene));
        assert!(tree.contains_key(key), "{scene}: the overlay is exposed");
        assert!(
            !tree.contains_key("scaffold"),
            "{scene}: the page behind it is hidden"
        );
    }
}

#[test]
fn player_controls_say_their_current_value() {
    let tree = nodes(&app("now-playing"));
    assert_eq!(field(&tree, "now-speed", "value"), Some("1.00×"));
    assert_eq!(field(&tree, "now-sleep", "name"), Some("Sleep timer"));
    assert_eq!(field(&tree, "now-sleep", "value"), Some("Off"));
    assert_eq!(field(&tree, "now-back", "value"), Some("15 seconds"));
    assert_eq!(field(&tree, "now-forward", "value"), Some("30 seconds"));
}

#[test]
fn the_panel_close_button_names_the_panel_it_closes() {
    let mut app = app("chapters-queue");
    assert_eq!(
        field(&nodes(&app), "panel-done", "name"),
        Some("Close chapters")
    );
    app.tap_key("tab-up-next");
    app.settle();
    assert_eq!(
        field(&nodes(&app), "panel-done", "name"),
        Some("Close up next")
    );
}

#[test]
fn book_rows_and_sort_options_expose_author_progress_and_selection() {
    let tree = nodes(&app("library-books"));
    let row = tree.get("book-lantern").expect("row");
    assert_eq!(row["description"], "By Mara Vale, 3h\u{a0}37m left");

    let tree = nodes(&app("sort-sheet"));
    let checked = |key: &str| {
        tree[key]["states"]
            .as_array()
            .is_some_and(|s| s.iter().any(|s| s == "checked"))
    };
    assert!(checked("sort-opt-0"), "the active sort is announced");
    assert!(!checked("sort-opt-1"));
}

#[test]
fn the_refresh_gesture_is_not_named_like_the_refresh_button() {
    let tree = nodes(&app("home"));
    assert_eq!(
        field(&tree, "refresh-home", "name"),
        Some("Refresh library")
    );
    let same = tree
        .values()
        .filter(|n| n.get("name").and_then(Value::as_str) == Some("Refresh library"))
        .count();
    assert_eq!(same, 1, "only the toolbar button carries the action name");
}

fn text_sizes(app: &TestApp<State>) -> HashMap<String, f32> {
    app.runtime()
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && !e.inert)
        .filter_map(|e| Some((e.text.filter(|t| !t.is_empty())?, e.text_style?.size)))
        .collect()
}

#[test]
fn text_follows_the_platform_text_size_live_and_on_a_cold_start() {
    for scene in ["home", "library-books", "settings", "now-playing"] {
        let mut live = app(scene);
        let normal = text_sizes(&live);
        live.runtime_mut().set_system_text_scale(1.3);
        live.settle();
        let live_sizes = text_sizes(&live);

        let mut cold = TestApp::phone(
            {
                let mut s = State::default();
                s.scene(scene);
                s
            },
            spec().view,
        );
        cold.runtime_mut().set_system_text_scale(1.3);
        cold.settle();
        let cold_sizes = text_sizes(&cold);

        let (mut compared, mut unchanged) = (0, 0);
        for (text, size) in &normal {
            let (Some(live_size), Some(cold_size)) = (live_sizes.get(text), cold_sizes.get(text))
            else {
                continue;
            };
            assert_eq!(
                live_size, cold_size,
                "{scene}: {text:?} differs between live change and cold start"
            );
            if live_size == size {
                unchanged += 1; // cover artwork keeps its own lettering
                continue;
            }
            assert!(
                (live_size / size - 1.3).abs() < 0.02,
                "{scene}: {text:?} went from {size} to {live_size}"
            );
            compared += 1;
        }
        assert!(compared >= 5, "{scene}: only {compared} texts scaled");
        assert!(
            unchanged <= compared / 3,
            "{scene}: {unchanged} texts ignore the setting"
        );
    }
}
