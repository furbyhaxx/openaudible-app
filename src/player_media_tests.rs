use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::model::{Chapter, demo_books};

fn book() -> Book {
    let mut book = demo_books().remove(0);
    book.title = "The Long Way".into();
    book.author = "Ada Writer".into();
    book.chapters = vec![
        Chapter {
            id: 0,
            start: 0.0,
            end: 60.0,
            title: "Opening".into(),
        },
        Chapter {
            id: 1,
            start: 60.0,
            end: 120.0,
            title: "The Long Way".into(),
        },
    ];
    book
}

#[test]
fn listening_time_follows_the_audio_not_the_wall_clock() {
    assert_eq!(listened_secs(2.0, 2.0, 1.0), 2.0);
    assert_eq!(
        listened_secs(2.0, 3.0, 1.5),
        2.0,
        "1.5x advances 3 s in 2 s"
    );
    assert_eq!(listened_secs(2.0, 0.0, 1.0), 0.0, "paused");
    assert_eq!(
        listened_secs(2.0, 30.0, 1.0),
        0.0,
        "a seek is not listening"
    );
    assert_eq!(
        listened_secs(3600.0, 0.0, 1.0),
        0.0,
        "a suspended process adds nothing"
    );
    assert_eq!(listened_secs(2.0, -20.0, 1.0), 0.0, "a rewind adds nothing");
    assert_eq!(listened_secs(f64::NAN, 1.0, 1.0), 0.0);
    assert_eq!(
        listened_secs(120.0, 120.0, 1.0),
        120.0,
        "audio that kept playing through a late poll"
    );
}

#[test]
fn media_fields_keep_the_book_identifiable_and_name_author_and_chapter() {
    let book = book();
    assert_eq!(
        media_fields(&book, Some(0)),
        Fields {
            title: "The Long Way".into(),
            artist: "Ada Writer · Opening".into(),
            album: "The Long Way".into(),
        }
    );
    assert_eq!(
        media_fields(&book, Some(1)).artist,
        "Ada Writer",
        "a chapter named like the book adds nothing"
    );
    assert_eq!(media_fields(&book, None).artist, "Ada Writer");
    let mut anonymous = book;
    anonymous.author.clear();
    assert_eq!(media_fields(&anonymous, Some(0)).artist, "Opening");
}

#[test]
fn background_clock_polls_while_playing_without_a_timer_and_stops_on_pause() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    let mut player = PlaybackController::default();
    player.setup(Arc::new(move || {
        counter.fetch_add(1, Ordering::SeqCst);
    }));
    assert!(!player.background_clock_running());
    player.load_demo(book(), 0.0, true);
    assert!(player.is_playing());
    assert!(player.background_clock_running());
    assert_eq!(player.sleep_timer(), crate::model::SleepTimer::Off);

    let mut waited = 0;
    while wakes.load(Ordering::SeqCst) == 0 && waited < 50 {
        std::thread::sleep(Duration::from_millis(100));
        waited += 1;
    }
    assert!(
        wakes.load(Ordering::SeqCst) > 0,
        "playback asks for polls with no timer and no frames"
    );

    player.pause();
    assert!(
        !player.background_clock_running(),
        "paused playback does not poll"
    );
    std::thread::sleep(Duration::from_millis(2300));
    let settled = wakes.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(2300));
    assert_eq!(wakes.load(Ordering::SeqCst), settled);
}

#[test]
fn hidden_window_only_wakes_frames_for_a_clock_timer() {
    let mut player = PlaybackController::default();
    player.setup(Arc::new(|| {}));
    player.load_demo(book(), 0.0, true);
    assert!(
        player.next_wake(1.0, true).is_some(),
        "visible: the next second boundary"
    );
    assert_eq!(
        player.next_wake(1.0, false),
        None,
        "hidden: the background clock carries playback"
    );
    player.set_sleep_timer(crate::model::SleepTimer::Minutes(1), 1.0);
    assert_eq!(player.next_wake(1.0, false), Some(61.0));
}

#[test]
fn artwork_follows_the_active_book() {
    let mut player = PlaybackController::default();
    player.load_demo(book(), 0.0, false);
    assert_eq!(
        player.missing_artwork(),
        Some(player.book().unwrap().id.as_str())
    );
    let id = player.book().unwrap().id.clone();
    player.set_artwork("other-book", b"late");
    assert!(
        player.missing_artwork().is_some(),
        "late art of another book is ignored"
    );
    player.set_artwork(&id, b"cover");
    assert_eq!(player.missing_artwork(), None);
    let again = player.book().unwrap().clone();
    player.load_demo(again, 0.0, false);
    assert_eq!(
        player.missing_artwork(),
        None,
        "re-activating the same book keeps its art"
    );
    let mut next = book();
    next.id = "next".into();
    player.load_demo(next, 0.0, false);
    assert_eq!(
        player.missing_artwork(),
        Some("next"),
        "another book starts without the previous art"
    );
}
