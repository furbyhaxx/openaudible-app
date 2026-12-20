use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::super::{MotionCapability, SleepSettings};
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

struct TempAudioDir(std::path::PathBuf);

impl TempAudioDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!(
            "oa-player-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write_wav(&self, name: &str, seconds: f64) -> String {
        let sample_rate: u32 = 8_000;
        let samples = (f64::from(sample_rate) * seconds).round() as u32;
        let data_bytes = samples * 2;
        let mut out = Vec::with_capacity(44 + data_bytes as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16_u32.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&1_u16.to_le_bytes());
        out.extend_from_slice(&sample_rate.to_le_bytes());
        out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        out.extend_from_slice(&2_u16.to_le_bytes());
        out.extend_from_slice(&16_u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_bytes.to_le_bytes());
        out.resize(44 + data_bytes as usize, 0);
        let file = self.0.join(name);
        std::fs::write(&file, out).unwrap();
        file.to_string_lossy().into_owned()
    }
}

impl Drop for TempAudioDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn file_jumps_and_chapter_skips_stay_distinct_across_spanning_chapters() {
    let dir = TempAudioDir::new();
    let f0 = dir.write_wav("01.wav", 6.0);
    let f1 = dir.write_wav("02.wav", 6.0);
    let f2 = dir.write_wav("03.wav", 6.0);

    let mut book = book();
    book.duration = 18.0;
    // Chapter 1 spans File 0 (0..6) and File 1 (6..12); Chapter 2 spans File 1 and File 2.
    book.chapters = vec![
        Chapter {
            id: 0,
            start: 0.0,
            end: 4.0,
            title: "Part One".into(),
        },
        Chapter {
            id: 1,
            start: 4.0,
            end: 10.0,
            title: "Spanning Bridge".into(),
        },
        Chapter {
            id: 2,
            start: 10.0,
            end: 18.0,
            title: "Finale".into(),
        },
    ];
    book.chapter_count = book.chapters.len();

    let tracks = vec![
        crate::local::LocalTrack::from_persisted(
            f0.clone(),
            None,
            "Track 1".into(),
            0.0,
            6.0,
            None,
            None,
            Some(true),
        ),
        crate::local::LocalTrack::from_persisted(
            f1.clone(),
            None,
            "Track 2".into(),
            6.0,
            6.0,
            None,
            None,
            Some(true),
        ),
        crate::local::LocalTrack::from_persisted(
            f2,
            None,
            "Track 3".into(),
            12.0,
            6.0,
            None,
            None,
            Some(true),
        ),
    ];

    let mut player = PlaybackController::default();
    player
        .play_local_book(book, tracks, f1.clone(), 1, Some(7.0), 0.0)
        .unwrap();
    assert_eq!(player.track_count(), 3);
    assert_eq!(player.track_index(), Some(1));
    assert_eq!(player.chapter_index(), Some(1));

    // Inside File 1 & Chapter 1 (7.0s): next_chapter goes to 10.0 (still File 1),
    // whereas next_track goes to File 2 (12.0, inside Chapter 2).
    player.next_chapter();
    assert_eq!(player.position(), 10.0);
    assert_eq!(player.chapter_index(), Some(2));
    assert_eq!(player.track_index(), Some(1));

    player.seek(7.0);
    player.next_track();
    assert_eq!(player.position(), 12.0);
    assert_eq!(player.track_index(), Some(2));
    assert_eq!(player.chapter_index(), Some(2));
    assert!(!player.can_next_track());

    // From File 1 (7.0s): prev_chapter jumps to Chapter 0 (0.0), while from File 1 (7.0s)
    // prev_track jumps to File 0 (0.0) and from File 2 (14.0s) prev_track jumps to File 1 (6.0),
    // still inside Chapter 1!
    player.seek(14.0);
    assert_eq!(player.track_index(), Some(2));
    assert_eq!(player.chapter_index(), Some(2));
    player.prev_track();
    assert_eq!(player.position(), 6.0);
    assert_eq!(player.track_index(), Some(1));
    assert_eq!(player.chapter_index(), Some(1));

    // On a chapterless multi-file book, MediaAction::Next/Previous fall back to file jumps.
    let mut no_ch = player.book().unwrap().clone();
    no_ch.chapters.clear();
    no_ch.chapter_count = 0;
    let tracks = vec![
        crate::local::LocalTrack::from_persisted(
            f0.clone(),
            None,
            "Track 1".into(),
            0.0,
            6.0,
            None,
            None,
            Some(true),
        ),
        crate::local::LocalTrack::from_persisted(
            f1,
            None,
            "Track 2".into(),
            6.0,
            6.0,
            None,
            None,
            Some(true),
        ),
    ];
    let path0 = tracks[0].path.clone();
    player
        .play_local_book(no_ch, tracks, path0, 0, Some(1.0), 0.0)
        .unwrap();
    assert!(!player.can_prev_chapter());
    assert!(!player.can_next_chapter());
    assert!(player.can_next_track());
    player.action(MediaAction::Next, 1.0);
    assert_eq!(player.track_index(), Some(1));
    assert_eq!(player.position(), 6.0);
}

#[test]
fn fade_extend_expiry_asleep_and_motion_access_restore_volume_without_restart() {
    let mut player = PlaybackController::default();
    player.setup(Arc::new(|| {}));
    player.load_demo(book(), 0.0, true);
    player.set_sleep_settings(SleepSettings {
        fade_out: true,
        shake_to_reset: true,
    });
    player.set_sleep_timer(crate::model::SleepTimer::Minutes(1), 0.0);

    // Hidden window wakes right at fade start (due - 15s = 45s).
    assert_eq!(player.next_wake(0.0, false), Some(45.0));
    assert!(!player.is_fading());
    assert!((player.current_volume() - 1.0).abs() < 0.001);

    // Mid-fade at 52.5s (7.5s left out of 15s -> 0.5 volume).
    player.poll_tick(52.5);
    assert!(player.is_fading());
    assert!((player.current_volume() - 0.5).abs() < 0.02);

    // Ducking composes with fade, and extending cancels fade while keeping ducking until FocusGained.
    player.action(MediaAction::FocusDuck(true), 52.5);
    assert!((player.current_volume() - 0.1).abs() < 0.02);
    assert!(player.extend_sleep_timer(5, 52.5));
    assert!(!player.is_fading());
    assert!((player.current_volume() - 0.2).abs() < 0.001);
    player.action(MediaAction::FocusGained, 52.5);
    assert!((player.current_volume() - 1.0).abs() < 0.001);

    // Native host has no sensor API: motion samples are ignored while manual extend works.
    assert_eq!(player.motion_capability(), MotionCapability::Unsupported);
    assert!(!player.feed_motion_sample(25.0, 0.0, 0.0, false, 53.0));
    assert!(!player.feed_motion_sample(25.0, 0.0, 0.0, false, 53.3));

    // Simulate a platform with an available motion sensor (e.g. mobile web).
    player.set_motion_capability(MotionCapability::Available);
    player.set_motion_access(true);
    player.set_sleep_timer(crate::model::SleepTimer::Minutes(1), 60.0);
    player.poll_tick(112.5);
    assert!(player.is_fading());
    assert!((player.current_volume() - 0.5).abs() < 0.02);

    // Single bump or NaN does not trigger; two shake peaks within 0.8s reset timer and restore volume.
    assert!(!player.feed_motion_sample(f64::NAN, 0.0, 0.0, false, 112.6));
    assert!(!player.feed_motion_sample(24.0, 0.0, 0.0, false, 112.7));
    assert!(player.feed_motion_sample(24.0, 0.0, 0.0, false, 112.9));
    assert!(!player.is_fading());
    assert!((player.current_volume() - 1.0).abs() < 0.001);
    assert!((player.sleep_timer_remaining().unwrap() - 60.0).abs() < 0.1);

    // Let timer expire asleep through fade: playback pauses, timer clears, volume restores to 1.0.
    player.poll_tick(165.0);
    assert!(player.is_fading());
    let tick = player.poll_tick(173.0);
    assert!(tick.slept);
    assert!(!player.is_playing());
    assert_eq!(player.sleep_timer(), crate::model::SleepTimer::Off);
    assert!((player.current_volume() - 1.0).abs() < 0.001);
    assert!(!player.background_clock_running());

    // Shaking after expiry must never restart playback.
    assert!(!player.feed_motion_sample(24.0, 0.0, 0.0, false, 176.0));
    assert!(!player.feed_motion_sample(24.0, 0.0, 0.0, false, 176.2));
    assert!(!player.is_playing());

    // Resume, start timer, then disable motion access: shakes ignored, manual extend still works.
    player.play(180.0);
    player.set_sleep_timer(crate::model::SleepTimer::Minutes(1), 180.0);
    player.poll_tick(230.0);
    assert!(player.is_fading());
    player.set_motion_access(false);
    assert!(!player.motion_access_enabled());
    assert!(!player.feed_motion_sample(24.0, 0.0, 0.0, false, 231.0));
    assert!(!player.feed_motion_sample(24.0, 0.0, 0.0, false, 231.2));
    assert!(player.is_fading());
    assert!(player.extend_sleep_timer(5, 231.3));
    assert!(!player.is_fading());
    assert!((player.current_volume() - 1.0).abs() < 0.001);
}

#[test]
fn transient_focus_loss_resumes_on_gain_unless_paused_unplugged_or_denied() {
    use hobel::AudioFocusEvent;

    let mut player = PlaybackController::default();
    player.setup(Arc::new(|| {}));
    player.load_demo(book(), 0.0, true);
    assert!(player.is_playing());

    // Transient loss pauses and keeps resume intent even though Hobel saw Paused published.
    player
        .controls
        .dispatch_focus(AudioFocusEvent::LostTransient);
    player.poll_tick(1.0);
    assert!(!player.is_playing());
    assert_eq!(
        player.controls.playback_status(),
        MediaPlaybackStatus::Paused
    );

    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(2.0);
    assert!(player.is_playing());
    assert_eq!(
        player.controls.playback_status(),
        MediaPlaybackStatus::Playing
    );

    // Manual pause via media controls during transient loss suppresses resume on gain.
    player
        .controls
        .dispatch_focus(AudioFocusEvent::LostTransient);
    player.poll_tick(3.0);
    assert!(!player.is_playing());
    player.controls.dispatch_action(MediaAction::Pause);
    player.poll_tick(4.0);
    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(5.0);
    assert!(!player.is_playing());

    // Manual UI pause during transient loss also suppresses resume on gain.
    player.play(6.0);
    assert!(player.is_playing());
    player
        .controls
        .dispatch_focus(AudioFocusEvent::LostTransient);
    player.poll_tick(7.0);
    assert!(!player.is_playing());
    player.pause();
    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(8.0);
    assert!(!player.is_playing());

    // Headphone disconnect during transient loss suppresses resume on gain.
    player.play(9.0);
    player
        .controls
        .dispatch_focus(AudioFocusEvent::LostTransient);
    player.poll_tick(10.0);
    player
        .controls
        .dispatch_focus(AudioFocusEvent::BecomingNoisy);
    player.poll_tick(11.0);
    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(12.0);
    assert!(!player.is_playing());

    // Permanent focus loss during transient loss suppresses resume on gain.
    player.play(13.0);
    player
        .controls
        .dispatch_focus(AudioFocusEvent::LostTransient);
    player.poll_tick(14.0);
    player.controls.dispatch_focus(AudioFocusEvent::Lost);
    player.poll_tick(15.0);
    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(16.0);
    assert!(!player.is_playing());
}

#[test]
fn denied_focus_gates_playback_across_start_and_async_load() {
    use hobel::AudioFocusEvent;

    let mut player = PlaybackController::default();
    player.setup(Arc::new(|| {}));
    player.load_demo(book(), 0.0, false);

    // Synchronous denial queued on focus request prevents starting audio.
    player.controls.dispatch_focus(AudioFocusEvent::Lost);
    player.play(1.0);
    assert!(!player.is_playing());
    assert_eq!(
        player.controls.playback_status(),
        MediaPlaybackStatus::Paused
    );

    // Asynchronous denial shortly after start pauses playback and blocks FocusGained auto-start.
    player.play(2.0);
    assert!(player.is_playing());
    player.controls.dispatch_focus(AudioFocusEvent::Lost);
    player.poll_tick(2.1);
    assert!(!player.is_playing());
    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(3.0);
    assert!(!player.is_playing());

    // Async play load interrupted by transient loss loads paused, then resumes on gain.
    let dir = TempAudioDir::new();
    let f0 = dir.write_wav("01.wav", 4.0);
    let tracks = vec![crate::local::LocalTrack::from_persisted(
        f0.clone(),
        None,
        "Track 1".into(),
        0.0,
        4.0,
        None,
        None,
        Some(true),
    )];
    let epoch = player.begin_play_focus();
    player
        .controls
        .dispatch_focus(AudioFocusEvent::LostTransient);
    player.poll_tick(4.0);
    assert!(player.focus_blocked_since(epoch));
    player
        .play_local_book_with_auto(book(), tracks, f0, 0, Some(0.0), 4.5, false)
        .unwrap();
    assert!(!player.is_playing());
    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(5.0);
    assert!(player.is_playing());
}

#[test]
fn ducking_persists_across_track_switch_and_book_switch_and_resets_on_stop() {
    use hobel::AudioFocusEvent;

    let dir = TempAudioDir::new();
    let f0 = dir.write_wav("01.wav", 6.0);
    let f1 = dir.write_wav("02.wav", 6.0);
    let mut b = book();
    b.duration = 12.0;
    let tracks = vec![
        crate::local::LocalTrack::from_persisted(
            f0.clone(),
            None,
            "Track 1".into(),
            0.0,
            6.0,
            None,
            None,
            Some(true),
        ),
        crate::local::LocalTrack::from_persisted(
            f1,
            None,
            "Track 2".into(),
            6.0,
            6.0,
            None,
            None,
            Some(true),
        ),
    ];
    let mut player = PlaybackController::default();
    player.setup(Arc::new(|| {}));
    player
        .play_local_book(b, tracks, f0, 0, Some(1.0), 0.0)
        .unwrap();
    player.controls.dispatch_focus(AudioFocusEvent::Duck);
    player.poll_tick(0.5);
    assert!(player.is_ducked());
    assert!((player.current_volume() - 0.2).abs() < 0.001);

    // Seeking into a replacement track keeps ducking.
    player.seek(7.0);
    assert!(player.is_ducked());
    assert!((player.current_volume() - 0.2).abs() < 0.001);

    // Switching books keeps ducking until FocusGained.
    let mut next = book();
    next.id = "next-book".into();
    player.load_demo(next, 1.0, true);
    assert!(player.is_playing());
    assert!(player.is_ducked());
    assert!((player.current_volume() - 0.2).abs() < 0.001);

    player.controls.dispatch_focus(AudioFocusEvent::Gained);
    player.poll_tick(1.5);
    assert!(!player.is_ducked());
    assert!((player.current_volume() - 1.0).abs() < 0.001);

    // Stopping clears any leftover ducking.
    player.controls.dispatch_focus(AudioFocusEvent::Duck);
    player.poll_tick(2.0);
    assert!(player.is_ducked());
    player.stop();
    assert!(!player.is_ducked());
    assert!((player.current_volume() - 1.0).abs() < 0.001);
}

#[test]
fn refresh_book_metadata_updates_title_and_chapters_for_active_book() {
    let mut b = book();
    b.title = "Offline Placeholder".into();
    b.chapters.clear();
    b.chapter_count = 0;
    let mut player = PlaybackController::default();
    player.load_demo(b, 0.0, false);
    player.seek(65.0);
    assert_eq!(player.chapter_index(), None);

    let updated = book();
    player.refresh_book_metadata(&updated);
    assert_eq!(player.book().unwrap().title, "The Long Way");
    assert_eq!(player.chapter_index(), Some(1));
}
