use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use super::{Client, Contributor, Item, extract_series_sequence, match_known_contributors};

fn spawn_mock_abs(responses: Vec<(&'static str, &'static str, &'static str)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock ABS");
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for _ in 0..responses.len() {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1))
                .unwrap_or("/");
            let (status, body) = responses
                .iter()
                .find(|(prefix, _, _)| path.starts_with(prefix))
                .map(|(_, status, body)| (*status, *body))
                .unwrap_or(("404 Not Found", "{}"));
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    format!("http://{addr}")
}

#[test]
fn expanded_item_preserves_contributor_ids_narrators_and_multi_series() {
    let json = r#"{
        "id": "book-1",
        "addedAt": 100,
        "media": {
            "duration": 3600.0,
            "metadata": {
                "title": "Dual Saga",
                "authors": [
                    {"id": "auth-1", "name": "Smith, John"},
                    {"id": "auth-2", "name": "Author B"}
                ],
                "narrators": ["Narrator One", "Narrator Two"],
                "series": [
                    {"id": "ser-1", "name": "First, Series", "sequence": "1.5"},
                    {"id": "ser-2", "name": "Second Series", "sequence": ""},
                    {"id": "ser-3", "name": "Third Series", "sequence": 2}
                ],
                "genres": ["Mystery", "Sci-Fi"]
            }
        }
    }"#;
    let item: Item = serde_json::from_str(json).expect("parse expanded ABS item");
    let book = item.into_book();
    assert_eq!(book.author, "Smith, John, Author B");
    assert_eq!(book.authors.len(), 2);
    assert_eq!(book.authors[0].id.as_deref(), Some("auth-1"));
    assert_eq!(book.authors[0].name, "Smith, John");
    assert_eq!(book.authors[1].id.as_deref(), Some("auth-2"));
    assert_eq!(book.narrators.len(), 2);
    assert_eq!(book.narrators[0].name, "Narrator One");
    assert_eq!(book.narrators[1].name, "Narrator Two");
    assert_eq!(book.series_entries.len(), 3);
    assert_eq!(book.series_entries[0].id.as_deref(), Some("ser-1"));
    assert_eq!(book.series_entries[0].name, "First, Series");
    assert_eq!(book.series_entries[0].sequence.as_deref(), Some("1.5"));
    assert_eq!(book.series_entries[1].name, "Second Series");
    assert_eq!(book.series_entries[1].sequence, None);
    assert_eq!(book.series_entries[2].sequence.as_deref(), Some("2"));
}

#[test]
fn matching_known_contributors_and_series_sequences_keeps_commas_intact() {
    let known = vec![
        Contributor {
            id: Some("a1".into()),
            name: "Smith, John".into(),
        },
        Contributor {
            id: Some("a2".into()),
            name: "Author B".into(),
        },
    ];
    let matched = match_known_contributors("Smith, John, Author B, Fallback C", &known);
    assert_eq!(
        matched,
        vec![
            Contributor {
                id: Some("a1".into()),
                name: "Smith, John".into()
            },
            Contributor {
                id: Some("a2".into()),
                name: "Author B".into()
            },
            Contributor {
                id: None,
                name: "Fallback C".into()
            },
        ]
    );

    let series_str = "Second Series #10, First, Series #1.5, Unnumbered, Series";
    assert_eq!(
        extract_series_sequence(series_str, "First, Series").as_deref(),
        Some("1.5")
    );
    assert_eq!(
        extract_series_sequence(series_str, "Second Series").as_deref(),
        Some("10")
    );
    assert_eq!(
        extract_series_sequence(series_str, "Unnumbered, Series"),
        None
    );
}

#[test]
fn library_fetch_enriches_facets_from_abs_and_falls_back_when_endpoints_missing() {
    let items_body = r#"{
        "results": [{
            "id": "b1",
            "addedAt": 200,
            "media": {
                "duration": 1800.0,
                "metadata": {
                    "title": "Comma Author Book",
                    "authorName": "Smith, John, Author B",
                    "narratorName": "Narrator One, Narrator Two",
                    "seriesName": "First, Series #1.5, Second Series #10",
                    "genres": []
                }
            }
        }],
        "total": 1
    }"#;
    let authors_body = r#"{"authors":[{"id":"auth-smith","name":"Smith, John"},{"id":"auth-b","name":"Author B"}]}"#;
    let narrators_body =
        r#"{"narrators":[{"id":"n1","name":"Narrator One"},{"id":"n2","name":"Narrator Two"}]}"#;
    let series_body = r#"{
        "results": [
            {"id":"s1","name":"First, Series","books":[{"id":"b1","media":{"metadata":{"seriesName":"First, Series #1.5, Second Series #10"}}}]},
            {"id":"s2","name":"Second Series","books":[{"id":"b1","media":{"metadata":{"seriesName":"First, Series #1.5, Second Series #10"}}}]}
        ],
        "total": 2
    }"#;
    let base = spawn_mock_abs(vec![
        ("/api/libraries/lib1/items", "200 OK", items_body),
        ("/api/libraries/lib1/authors", "200 OK", authors_body),
        ("/api/libraries/lib1/narrators", "200 OK", narrators_body),
        ("/api/libraries/lib1/series", "200 OK", series_body),
    ]);
    let client = Client::new(&base).unwrap();
    let books = pollster::block_on(client.fetch_library_items("lib1")).expect("fetch library");
    assert_eq!(books.len(), 1);
    let b = &books[0];
    assert_eq!(b.author_entries().len(), 2);
    assert_eq!(b.author_entries()[0].id.as_deref(), Some("auth-smith"));
    assert_eq!(b.author_entries()[0].name, "Smith, John");
    assert_eq!(b.author_entries()[1].name, "Author B");
    assert_eq!(b.narrator_entries().len(), 2);
    assert_eq!(b.narrator_entries()[0].id.as_deref(), Some("n1"));
    assert_eq!(b.series_entries_resolved().len(), 2);
    assert_eq!(
        b.series_sequence_for("First, Series").as_deref(),
        Some("1.5")
    );
    assert_eq!(
        b.series_sequence_for("Second Series").as_deref(),
        Some("10")
    );

    // Minimal server without /authors, /narrators, /series still succeeds cleanly via string fallback.
    let minimal_base = spawn_mock_abs(vec![
        ("/api/libraries/lib1/items", "200 OK", items_body),
        ("/api/libraries/lib1/authors", "404 Not Found", "{}"),
        ("/api/libraries/lib1/narrators", "404 Not Found", "{}"),
        ("/api/libraries/lib1/series", "404 Not Found", "{}"),
    ]);
    let minimal_client = Client::new(&minimal_base).unwrap();
    let fallback_books =
        pollster::block_on(minimal_client.fetch_library_items("lib1")).expect("fallback fetch");
    assert_eq!(fallback_books.len(), 1);
    assert_eq!(fallback_books[0].narrator_entries().len(), 2);
    assert_eq!(
        fallback_books[0]
            .series_sequence_for("Second Series")
            .as_deref(),
        Some("10")
    );
}
