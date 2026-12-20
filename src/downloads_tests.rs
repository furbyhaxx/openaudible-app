use super::{CACHE_LIMIT_BYTES, RemoteTrack, Store};

fn book(id: &str) -> crate::model::Book {
    let mut book = crate::model::demo_books().remove(0);
    book.id = id.into();
    book
}

fn tracks(n: usize) -> Vec<RemoteTrack> {
    tracks_with_size(n, 0)
}

fn tracks_with_size(n: usize, size: u64) -> Vec<RemoteTrack> {
    (0..n)
        .map(|i| RemoteTrack {
            content_url: format!("/api/items/x/file/{i}"),
            start_offset: i as f64 * 100.0,
            duration: 100.0,
            mime_type: "audio/mp4".into(),
            size,
        })
        .collect()
}

fn temp_root(tag: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("oa-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    root
}

#[test]
fn the_cache_drops_the_least_recently_played_books_but_never_downloads_or_the_playing_one() {
    let store = Store::at("/nonexistent");
    for (id, used, pinned) in [
        ("old", 1, false),
        ("playing", 2, false),
        ("new", 3, false),
        ("kept", 0, true),
    ] {
        store.track_book(&book(id), &tracks(1), pinned, used);
        store.lock().get_mut(id).unwrap().tracks[0].complete = true;
        store.lock().get_mut(id).unwrap().tracks[0].size = 400;
    }
    assert_eq!(
        store.over_limit(Some("playing"), 1200),
        Vec::<String>::new()
    );
    assert_eq!(
        store.over_limit(Some("playing"), 1000),
        vec!["old".to_string()]
    );
    assert_eq!(
        store.over_limit(Some("playing"), 0),
        vec!["old".to_string(), "new".to_string()]
    );
    assert_eq!(store.usage(), (400, 1200));
}

#[test]
fn per_track_budget_counts_partial_bytes_and_evicts_older_tracks_of_active_book() {
    let root = temp_root("downloads-per-track");
    let store = Store::at(&root);

    store.track_book(&book("srv:big"), &tracks_with_size(3, 400), false, 10);
    for (idx, ms) in [(0, 100), (1, 200)] {
        let (_, dest) = store.part_and_final("srv:big", idx).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, vec![b'a'; 400]).unwrap();
        store.finish_track("srv:big", idx, 400).unwrap();
        store.touch_track("srv:big", idx, ms);
    }
    let (part2, _) = store.part_and_final("srv:big", 2).unwrap();
    std::fs::write(&part2, vec![b'p'; 250]).unwrap();
    store.sync_part_size("srv:big", 2);
    store.touch_track("srv:big", 2, 300);

    // An older book whose track was touched more recently must outlive older tracks of srv:big.
    store.track_book(&book("srv:older"), &tracks_with_size(1, 300), false, 5);
    let (_, older_dest) = store.part_and_final("srv:older", 0).unwrap();
    std::fs::create_dir_all(older_dest.parent().unwrap()).unwrap();
    std::fs::write(&older_dest, vec![b'b'; 300]).unwrap();
    store.finish_track("srv:older", 0, 300).unwrap();
    store.touch_track("srv:older", 0, 250);
    store.save("srv:older").unwrap();

    // Total unpinned = 400 + 400 + 250 (partial!) + 300 = 1350.
    assert_eq!(store.usage(), (0, 1350));

    // Only track 2 of srv:big is kept; older tracks 0 and 1 of the active book are evicted
    // before srv:older (touched at 250).
    let victims = store.over_limit_tracks(Some(("srv:big", 2)), 600);
    assert_eq!(
        victims,
        vec![("srv:big".to_string(), 0), ("srv:big".to_string(), 1)]
    );
    let plan = store.evict_tracks(&victims);
    store.apply_eviction(plan);
    assert_eq!(store.usage(), (0, 550));
    assert!(store.cached_track("srv:big", 0).is_none());
    assert!(store.cached_track("srv:big", 1).is_none());
    assert!(store.cached_track("srv:older", 0).is_some());

    // Recency survives restart.
    let reopened = Store::at(&root);
    reopened.load();
    assert_eq!(reopened.usage(), (0, 550));
    assert_eq!(
        reopened.manifest("srv:older").unwrap().tracks[0].last_used_ms,
        250
    );

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn load_reconciles_orphan_folders_and_partial_files_after_interrupted_first_fetch() {
    let root = temp_root("downloads-orphans");
    let store = Store::at(&root);
    store.track_book(&book("srv:partial"), &tracks_with_size(1, 500), false, 10);
    let (part, _) = store.part_and_final("srv:partial", 0).unwrap();
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(&part, vec![b'x'; 123]).unwrap();
    std::fs::write(
        part.parent().unwrap().join("stale-leftover.m4a"),
        b"garbage",
    )
    .unwrap();
    store.save("srv:partial").unwrap();

    // Also create an orphaned folder without manifest.json and a stray root file.
    let orphan_dir = root.join("b-deadbeefcafebabe");
    std::fs::create_dir_all(&orphan_dir).unwrap();
    std::fs::write(orphan_dir.join("000-orphan.m4a.part"), vec![b'z'; 999]).unwrap();
    std::fs::write(root.join("stray.tmp"), b"tmp").unwrap();

    let reopened = Store::at(&root);
    reopened.load();
    assert_eq!(reopened.usage(), (0, 123));
    assert!(!orphan_dir.exists());
    assert!(!root.join("stray.tmp").exists());
    assert!(!part.parent().unwrap().join("stale-leftover.m4a").exists());
    assert!(part.exists());

    // Clearing cache removes the unpinned partial folder cleanly.
    let plan = reopened.clear_cache(None);
    reopened.apply_eviction(plan);
    assert_eq!(reopened.usage(), (0, 0));
    assert!(!part.parent().unwrap().exists());

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn downloads_survive_a_restart_and_a_lost_file_counts_as_missing() {
    let root = temp_root("downloads");
    let store = Store::at(&root);
    store.track_book(&book("srv:a"), &tracks(2), true, 5);
    for track in 0..2 {
        let (_, dest) = store.part_and_final("srv:a", track).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"audio").unwrap();
        store.finish_track("srv:a", track, 5).unwrap();
    }
    assert!(store.is_complete("srv:a"));

    let reopened = Store::at(&root);
    reopened.load();
    assert!(reopened.is_complete("srv:a") && reopened.is_pinned("srv:a"));
    assert_eq!(reopened.manifest("srv:a").unwrap().book.id, "srv:a");

    std::fs::remove_file(reopened.cached_track("srv:a", 1).unwrap()).unwrap();
    let again = Store::at(&root);
    again.load();
    assert!(!again.is_complete("srv:a"));
    assert!(again.cached_track("srv:a", 0).is_some() && again.cached_track("srv:a", 1).is_none());
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn upsert_book_bumps_generation_and_retires_stale_track_files_and_populates_sizes() {
    let root = temp_root("downloads-gen");
    let store = Store::at(&root);
    let b = book("srv:gen");

    // Start with unknown size (streaming cache) and finish track 0.
    let u1 = store.upsert_book(&b, &tracks(1), false, 1).unwrap();
    assert_eq!(u1.generation, 1);
    let (_, dest1) = store.part_and_final("srv:gen", 0).unwrap();
    std::fs::create_dir_all(dest1.parent().unwrap()).unwrap();
    std::fs::write(&dest1, b"hello").unwrap();
    store
        .finish_track_checked("srv:gen", 0, Some(1), Some(&dest1), 5, Some(2))
        .unwrap();

    // Same tracks with newly supplied size on an incomplete track updates size without bumping generation.
    let mut t2 = tracks_with_size(2, 0);
    t2[1].size = 250;
    let u_expand = store.upsert_book(&b, &t2, true, 3).unwrap();
    assert!(u_expand.changed);
    assert_eq!(u_expand.generation, 2);
    assert!(u_expand.stale_files.contains(&dest1));
    store.delete_paths(u_expand.stale_files);
    assert!(!dest1.exists());

    // Old-generation worker completing late cannot overwrite generation 2.
    std::fs::write(&dest1, b"stale").unwrap();
    assert!(
        store
            .finish_track_checked("srv:gen", 0, Some(1), Some(&dest1), 5, Some(4))
            .is_err()
    );
    assert!(!dest1.exists());
    assert!(!store.is_complete("srv:gen"));

    // Matching tracks with newly known size on track 0 updates size without changing generation.
    t2[0].size = 123;
    let u_same = store.upsert_book(&b, &t2, true, 5).unwrap();
    assert!(!u_same.changed);
    assert_eq!(u_same.generation, 2);
    assert_eq!(store.manifest("srv:gen").unwrap().tracks[0].size, 123);

    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn oversize_cache_limit_constant_is_one_gigabyte() {
    assert_eq!(CACHE_LIMIT_BYTES, 1_000_000_000);
}

#[cfg(not(target_arch = "wasm32"))]
mod fetch_tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use super::super::{RemoteTrack, Store, fetch, fetch_bounded};

    const V1: &str = "\"v1\"";

    #[derive(Debug)]
    struct Req {
        range: Option<String>,
        if_range: Option<String>,
    }

    type Reply = Box<dyn FnOnce(&Req) -> Vec<u8> + Send>;

    /// Serves one scripted reply per connection on a private loopback port and returns the
    /// requests it saw. Stops early when the client makes fewer requests than scripted.
    fn serve(replies: Vec<Reply>) -> (String, JoinHandle<Vec<Req>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(10);
            for reply in replies {
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(_) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(_) => return seen,
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).unwrap_or(0) == 0 {
                        break;
                    }
                    head.push(byte[0]);
                }
                let text = String::from_utf8_lossy(&head).to_ascii_lowercase();
                let header = |name: &str| {
                    text.lines()
                        .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
                        .map(|v| v.trim().to_string())
                };
                let req = Req {
                    range: header("range"),
                    if_range: header("if-range"),
                };
                let _ = stream.write_all(&reply(&req));
                seen.push(req);
            }
            seen
        });
        (url, thread)
    }

    /// A raw response that declares `declared` body bytes and sends `body`.
    fn response(status: &str, headers: &[(&str, String)], declared: usize, body: &[u8]) -> Vec<u8> {
        let mut out =
            format!("HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {declared}\r\n");
        for (name, value) in headers {
            out.push_str(&format!("{name}: {value}\r\n"));
        }
        out.push_str("\r\n");
        let mut out = out.into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn full(object: &[u8], etag: Option<&str>) -> Reply {
        let object = object.to_vec();
        let headers: Vec<_> = etag.map(|e| ("etag", e.to_string())).into_iter().collect();
        Box::new(move |_| response("200 OK", &headers, object.len(), &object))
    }

    /// A 206 for the object from `start`, with `content_range` and `etag` as given.
    fn partial(
        object: &[u8],
        start: usize,
        content_range: Option<String>,
        etag: Option<&str>,
    ) -> Reply {
        let body = object[start..].to_vec();
        let mut headers: Vec<_> = etag.map(|e| ("etag", e.to_string())).into_iter().collect();
        headers.extend(content_range.map(|v| ("content-range", v)));
        Box::new(move |_| response("206 Partial Content", &headers, body.len(), &body))
    }

    fn range(start: usize, end: usize, total: &str) -> Option<String> {
        Some(format!("bytes {start}-{end}/{total}"))
    }

    /// A deterministic pseudo-random object, so a wrong splice cannot go unnoticed.
    fn object() -> Vec<u8> {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        (0..200_000)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    struct Fixture {
        dir: PathBuf,
        part: PathBuf,
        dest: PathBuf,
        cancel: AtomicBool,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("oa-fetch-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self {
                part: dir.join("0.part"),
                dest: dir.join("0.m4a"),
                dir,
                cancel: AtomicBool::new(false),
            }
        }

        fn fetch(&self, url: &str) -> Result<u64, String> {
            fetch(
                url,
                "Bearer t",
                &self.part,
                &self.dest,
                &self.cancel,
                |_, _| {},
            )
        }

        /// Cuts a download off after `cut` bytes of `object`; returns how many the part holds.
        fn interrupt(&self, object: &[u8], cut: usize, etag: Option<&str>) -> usize {
            let headers: Vec<_> = etag.map(|e| ("etag", e.to_string())).into_iter().collect();
            let (url, server) = serve(vec![Box::new({
                let body = object[..cut].to_vec();
                let declared = object.len();
                move |_| response("200 OK", &headers, declared, &body)
            })]);
            assert!(self.fetch(&url).is_err());
            server.join().unwrap();
            let held = std::fs::metadata(&self.part).unwrap().len() as usize;
            assert_eq!(held, cut);
            assert!(!self.dest.exists());
            held
        }

        fn finish(self, object: &[u8]) {
            assert_eq!(std::fs::read(&self.dest).unwrap(), object);
            assert!(!self.part.exists());
            assert!(!super::super::disk::origin_path(&self.part).exists());
            std::fs::remove_dir_all(&self.dir).unwrap();
        }
    }

    #[test]
    fn a_valid_range_answer_continues_the_part() {
        let object = object();
        let fx = Fixture::new("valid");
        let half = fx.interrupt(&object, 70_000, Some(V1));
        let len = object.len();
        let (url, server) = serve(vec![partial(
            &object,
            half,
            range(half, len - 1, &len.to_string()),
            Some(V1),
        )]);
        assert_eq!(fx.fetch(&url), Ok(len as u64));
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].range.as_deref(),
            Some(format!("bytes={half}-").as_str())
        );
        assert_eq!(
            seen[0].if_range.as_deref(),
            Some(V1.to_ascii_lowercase().as_str())
        );
        fx.finish(&object);
    }

    #[test]
    fn a_part_without_validators_on_either_side_continues_when_the_range_checks_out() {
        let object = object();
        let len = object.len();
        let fx = Fixture::new("plain");
        let half = fx.interrupt(&object, 1_000, None);
        let (url, server) = serve(vec![partial(
            &object,
            half,
            range(half, len - 1, &len.to_string()),
            None,
        )]);
        assert_eq!(fx.fetch(&url), Ok(len as u64));
        assert_eq!(server.join().unwrap().len(), 1);
        fx.finish(&object);
    }

    #[test]
    fn an_invalid_range_answer_restarts_from_the_first_byte() {
        let object = object();
        let len = object.len();
        let half = 90_000;
        let total = len.to_string();
        let cases: Vec<(&str, Reply)> = vec![
            (
                "wrong offset",
                partial(
                    &object,
                    half + 10,
                    range(half + 10, len - 1, &total),
                    Some(V1),
                ),
            ),
            ("no content-range", partial(&object, half, None, Some(V1))),
            (
                "end before start",
                partial(
                    &object,
                    half,
                    Some(format!("bytes {half}-{}/{total}", half - 1)),
                    Some(V1),
                ),
            ),
            (
                "unknown total",
                partial(&object, half, range(half, len - 1, "*"), Some(V1)),
            ),
            (
                "other unit",
                partial(
                    &object,
                    half,
                    Some(format!("items {half}-{}/{total}", len - 1)),
                    Some(V1),
                ),
            ),
            (
                "changed total",
                partial(
                    &object,
                    half,
                    range(half, len, &(len + 1).to_string()),
                    Some(V1),
                ),
            ),
            (
                "length disagrees with range",
                partial(&object, half + 5, range(half, len - 1, &total), Some(V1)),
            ),
            (
                "changed validator",
                partial(&object, half, range(half, len - 1, &total), Some("\"v2\"")),
            ),
            (
                "missing validator",
                partial(&object, half, range(half, len - 1, &total), None),
            ),
        ];
        for (name, bad) in cases {
            let fx = Fixture::new("bad-range");
            fx.interrupt(&object, half, Some(V1));
            let (url, server) = serve(vec![bad, full(&object, Some("\"v2\""))]);
            assert_eq!(fx.fetch(&url), Ok(len as u64), "{name}");
            let seen = server.join().unwrap();
            assert_eq!(seen.len(), 2, "{name}");
            assert!(
                seen[0].range.is_some() && seen[1].range.is_none() && seen[1].if_range.is_none(),
                "{name}"
            );
            fx.finish(&object);
        }
    }

    #[test]
    fn a_full_answer_to_a_range_request_replaces_the_part() {
        let object = object();
        let fx = Fixture::new("full");
        fx.interrupt(&object, 50_000, Some(V1));
        let (url, server) = serve(vec![full(&object, Some("\"v2\""))]);
        assert_eq!(fx.fetch(&url), Ok(object.len() as u64));
        let seen = server.join().unwrap();
        assert_eq!((seen.len(), seen[0].range.is_some()), (1, true));
        fx.finish(&object);
    }

    #[test]
    fn an_unsatisfiable_range_discards_the_part_and_downloads_again() {
        let object = object();
        let fx = Fixture::new("416");
        fx.interrupt(&object, 50_000, Some(V1));
        let unsatisfiable: Reply = Box::new({
            let headers = vec![("content-range", format!("bytes */{}", object.len() - 1))];
            move |_| response("416 Range Not Satisfiable", &headers, 0, b"")
        });
        let (url, server) = serve(vec![unsatisfiable, full(&object, Some(V1))]);
        assert_eq!(fx.fetch(&url), Ok(object.len() as u64));
        let seen = server.join().unwrap();
        assert!(seen.len() == 2 && seen[0].range.is_some() && seen[1].range.is_none());
        fx.finish(&object);
    }

    #[test]
    fn truncated_data_is_never_published_and_the_next_try_continues() {
        let object = object();
        let len = object.len();
        let fx = Fixture::new("truncated");
        let first = fx.interrupt(&object, 40_000, Some(V1));
        let short: Reply = Box::new({
            let body = object[first..first + 30_000].to_vec();
            let headers = vec![
                ("etag", V1.to_string()),
                ("content-range", format!("bytes {first}-{}/{len}", len - 1)),
            ];
            let declared = len - first;
            move |_| response("206 Partial Content", &headers, declared, &body)
        });
        let (url, server) = serve(vec![short]);
        assert!(fx.fetch(&url).is_err());
        server.join().unwrap();
        assert!(!fx.dest.exists());
        let held = std::fs::metadata(&fx.part).unwrap().len() as usize;
        assert_eq!(held, first + 30_000);
        assert_eq!(std::fs::read(&fx.part).unwrap(), &object[..held]);

        let (url, server) = serve(vec![partial(
            &object,
            held,
            range(held, len - 1, &len.to_string()),
            Some(V1),
        )]);
        assert_eq!(fx.fetch(&url), Ok(len as u64));
        let seen = server.join().unwrap();
        assert_eq!(
            seen[0].range.as_deref(),
            Some(format!("bytes={held}-").as_str())
        );
        fx.finish(&object);
    }

    #[test]
    fn an_error_status_keeps_the_part_for_the_next_try() {
        let object = object();
        let fx = Fixture::new("503");
        fx.interrupt(&object, 40_000, Some(V1));
        let (url, server) = serve(vec![Box::new(|_| {
            response("503 Service Unavailable", &[], 0, b"")
        })]);
        assert_eq!(
            fx.fetch(&url),
            Err("The server answered HTTP 503.".to_string())
        );
        server.join().unwrap();
        assert_eq!(std::fs::metadata(&fx.part).unwrap().len(), 40_000);
        std::fs::remove_dir_all(&fx.dir).unwrap();
    }

    #[test]
    fn a_file_that_misses_the_announced_size_is_not_marked_finished() {
        let root = std::env::temp_dir().join(format!("oa-fetch-size-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let store = Store::at(&root);
        let track = |size| RemoteTrack {
            content_url: "/t".into(),
            start_offset: 0.0,
            duration: 1.0,
            mime_type: "audio/mp4".into(),
            size,
        };
        let mut book = crate::model::demo_books().remove(0);
        book.id = "srv:size".into();
        assert!(store.track_book(&book, &[track(10)], true, 1));
        let (_, dest) = store.part_and_final("srv:size", 0).unwrap();
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"123456789").unwrap();
        assert!(store.finish_track("srv:size", 0, 9).is_err());
        assert!(!store.is_complete("srv:size") && !dest.exists());
        std::fs::write(&dest, b"1234567890").unwrap();
        store.finish_track("srv:size", 0, 10).unwrap();
        assert!(store.is_complete("srv:size"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn fetch_bounded_rejects_oversized_cache_tracks_without_saving() {
        let object = object();
        let fx = Fixture::new("oversize");
        let (url, server) = serve(vec![full(&object, Some(V1))]);
        let err = fetch_bounded(
            &url,
            "Bearer t",
            &fx.part,
            &fx.dest,
            &fx.cancel,
            Some(50_000),
            |_, _| {},
        )
        .unwrap_err();
        assert_eq!(err, "Track exceeds cache budget.");
        server.join().unwrap();
        assert!(!fx.part.exists());
        assert!(!fx.dest.exists());
        std::fs::remove_dir_all(&fx.dir).unwrap();
    }
}
