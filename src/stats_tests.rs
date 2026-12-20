use std::sync::Arc;

use hobel::test::TestApp;
use hobel::{App, Key};

use super::*;
use crate::i18n::LanguageMode;
use crate::local::{GroupingMode, LocalSourceConfig};
use crate::model::demo_books;
use crate::{State, spec};

fn utc_ms(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8) -> i64 {
    let date = CalendarDate::new(year, month, day).expect("valid date");
    let days = date.days_since_epoch();
    let sod = i64::from(hour) * 3600 + i64::from(min) * 60 + i64::from(sec);
    (days * 86_400 + sod) * 1000
}

fn local_ms(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8, offset_secs: i32) -> i64 {
    utc_ms(year, month, day, hour, min, sec) - i64::from(offset_secs) * 1000
}

fn isolated_state(books: Vec<crate::model::Book>) -> State {
    let mut state = State::default();
    state.onboarding.open = false;
    state.local_sources.push(LocalSourceConfig {
        id: "local-1".into(),
        name: "Local".into(),
        path: "/tmp/nonexistent-stats-test".into(),
        grouping: GroupingMode::Auto,
        enabled: true,
    });
    state.books = Arc::new(books);
    state.rebuild_book_index();
    state
}

fn demo_books_tagged_as_demo() -> Vec<crate::model::Book> {
    demo_books()
}

#[test]
fn calendar_date_handles_leap_years_centuries_and_serialization() {
    let cases = [
        (1969, 12, 31),
        (1970, 1, 1),
        (1900, 2, 28),
        (1900, 3, 1),
        (2000, 2, 29),
        (2024, 2, 29),
        (2026, 12, 31),
        (2027, 1, 1),
    ];
    for (y, m, d) in cases {
        let date = CalendarDate::new(y, m, d).unwrap();
        assert_eq!(
            CalendarDate::from_days_since_epoch(date.days_since_epoch()),
            date
        );
        let json = serde_json::to_string(&date).unwrap();
        let parsed: CalendarDate = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, date);
    }

    assert_eq!(
        CalendarDate::new(2024, 2, 29).unwrap().succ(),
        CalendarDate::new(2024, 3, 1).unwrap()
    );
    assert_eq!(
        CalendarDate::new(2025, 2, 28).unwrap().succ(),
        CalendarDate::new(2025, 3, 1).unwrap()
    );
    assert!(CalendarDate::new(2025, 2, 29).is_none());
    assert!(CalendarDate::new(1900, 2, 29).is_none());
    assert!(CalendarDate::parse("2026-13-01").is_none());
    assert!(CalendarDate::parse("2026-02-29").is_none());
}

#[test]
fn splitting_intervals_respects_exact_midnight_and_non_utc_offsets() {
    let plus_1 = StatsClock::fixed(0, TimeZoneRule::FixedOffset(3600));
    let start = local_ms(2026, 12, 19, 23, 58, 0, 3600);
    let exact_midnight = local_ms(2026, 12, 20, 0, 0, 0, 3600);
    assert_eq!(
        split_interval_by_local_day(start, exact_midnight, &plus_1),
        vec![(CalendarDate::new(2026, 12, 19).unwrap(), 120_000)]
    );

    let after_midnight = local_ms(2026, 12, 20, 0, 2, 0, 3600);
    assert_eq!(
        split_interval_by_local_day(start, after_midnight, &plus_1),
        vec![
            (CalendarDate::new(2026, 12, 19).unwrap(), 120_000),
            (CalendarDate::new(2026, 12, 20).unwrap(), 120_000),
        ]
    );

    // Negative offset (-05:00) and half-hour offset (+05:30).
    let minus_5 = StatsClock::fixed(0, TimeZoneRule::FixedOffset(-5 * 3600));
    let ny_start = utc_ms(2026, 12, 20, 4, 59, 0); // 23:59 local Dec 19
    let ny_end = utc_ms(2026, 12, 20, 5, 1, 0); // 00:01 local Dec 20
    assert_eq!(
        split_interval_by_local_day(ny_start, ny_end, &minus_5),
        vec![
            (CalendarDate::new(2026, 12, 19).unwrap(), 60_000),
            (CalendarDate::new(2026, 12, 20).unwrap(), 60_000),
        ]
    );

    let ist = StatsClock::fixed(0, TimeZoneRule::FixedOffset(5 * 3600 + 1800));
    let ist_start = utc_ms(2026, 12, 19, 18, 29, 0); // 23:59 IST Dec 19
    let ist_end = utc_ms(2026, 12, 19, 18, 31, 0); // 00:01 IST Dec 20
    assert_eq!(
        split_interval_by_local_day(ist_start, ist_end, &ist),
        vec![
            (CalendarDate::new(2026, 12, 19).unwrap(), 60_000),
            (CalendarDate::new(2026, 12, 20).unwrap(), 60_000),
        ]
    );
}

#[test]
fn splitting_intervals_handles_dst_spring_forward_and_fall_back() {
    // Spring-forward: at 2026-03-29 01:00 UTC (02:00 CET -> 03:00 CEST), offset goes +3600 -> +7200.
    let spring_utc = utc_ms(2026, 3, 29, 1, 0, 0);
    let spring_tz = TimeZoneRule::Custom(Arc::new(
        move |ms| {
            if ms < spring_utc { 3600 } else { 7200 }
        },
    ));
    let spring_clock = StatsClock::fixed(0, spring_tz);
    // 2026-03-29 00:30 CET (+01:00) -> 2026-03-30 00:30 CEST (+02:00) = 23 real hours.
    let start = local_ms(2026, 3, 29, 0, 30, 0, 3600);
    let end = local_ms(2026, 3, 30, 0, 30, 0, 7200);
    assert_eq!(end - start, 23 * 3600 * 1000);
    assert_eq!(
        split_interval_by_local_day(start, end, &spring_clock),
        vec![
            (
                CalendarDate::new(2026, 3, 29).unwrap(),
                (22 * 3600 + 1800) * 1000
            ),
            (CalendarDate::new(2026, 3, 30).unwrap(), 1800 * 1000),
        ]
    );

    // Fall-back: at 2026-10-25 01:00 UTC (03:00 CEST -> 02:00 CET), offset goes +7200 -> +3600.
    let fall_utc = utc_ms(2026, 10, 25, 1, 0, 0);
    let fall_tz = TimeZoneRule::Custom(Arc::new(move |ms| if ms < fall_utc { 7200 } else { 3600 }));
    let fall_clock = StatsClock::fixed(0, fall_tz);
    // 2026-10-25 00:30 CEST (+02:00) -> 2026-10-26 00:30 CET (+01:00) = 25 real hours.
    let start = local_ms(2026, 10, 25, 0, 30, 0, 7200);
    let end = local_ms(2026, 10, 26, 0, 30, 0, 3600);
    assert_eq!(end - start, 25 * 3600 * 1000);
    assert_eq!(
        split_interval_by_local_day(start, end, &fall_clock),
        vec![
            (
                CalendarDate::new(2026, 10, 25).unwrap(),
                (24 * 3600 + 1800) * 1000
            ),
            (CalendarDate::new(2026, 10, 26).unwrap(), 1800 * 1000),
        ]
    );
}

#[test]
fn streak_respects_today_yesterday_missed_day_and_future_dates() {
    let mut stats = ListeningStats::default();
    let d18 = CalendarDate::new(2026, 12, 18).unwrap();
    let d19 = CalendarDate::new(2026, 12, 19).unwrap();
    let d20 = CalendarDate::new(2026, 12, 20).unwrap();
    let d21 = CalendarDate::new(2026, 12, 21).unwrap();
    let d25 = CalendarDate::new(2026, 12, 25).unwrap();

    stats.daily.insert(
        d18,
        DayStats {
            millis: 60_000,
            sessions: 1,
        },
    );
    stats.daily.insert(
        d19,
        DayStats {
            millis: 120_000,
            sessions: 1,
        },
    );
    // Future-dated artifact (e.g. clock was briefly set forward) must not break or overflow.
    stats.daily.insert(
        d25,
        DayStats {
            millis: 30_000,
            sessions: 1,
        },
    );

    assert_eq!(stats.streak_on(d19), 2);
    // Still alive on Dec 20 before listening today because yesterday (Dec 19) was active.
    assert_eq!(stats.streak_on(d20), 2);
    // Missed Dec 20 completely -> broken by Dec 21.
    assert_eq!(stats.streak_on(d21), 0);
    assert_eq!(stats.longest_streak(), 2);

    // Listening on Dec 21 starts a fresh 1-day streak while preserving longest = 2.
    stats.daily.insert(
        d21,
        DayStats {
            millis: 10_000,
            sessions: 1,
        },
    );
    assert_eq!(stats.streak_on(d21), 1);
    assert_eq!(stats.longest_streak(), 2);
}

#[test]
fn clock_edge_cases_backward_jumps_unavailable_rtc_and_120hz_precision() {
    let mut stats = ListeningStats::default();
    let mut tracker = ListenTracker::default();
    let t0 = utc_ms(2026, 12, 20, 12, 0, 0);
    let clock = StatsClock::anchored(t0, 0.0, TimeZoneRule::FixedOffset(0));

    // Start playing at 12:00:00.
    let out = tracker.update(
        &mut stats,
        &clock,
        0.0,
        Some(("b1", "Book One")),
        true,
        true,
        0.0,
        1.0,
    );
    assert!(out.session_started);
    assert_eq!(stats.sessions, 1);

    // 120 Hz frames for 1 second -> exact 1000 ms without floating-point loss.
    for frame in 1..=120 {
        let now = f64::from(frame) / 120.0;
        tracker.update(
            &mut stats,
            &clock,
            now,
            Some(("b1", "Book One")),
            true,
            true,
            now,
            1.0,
        );
    }
    assert_eq!(stats.total_millis, 1000);

    // Monotonic clock steps backward (should add 0 ms, never subtract or panic).
    tracker.update(
        &mut stats,
        &clock,
        0.5,
        Some(("b1", "Book One")),
        true,
        true,
        0.5,
        1.0,
    );
    assert_eq!(stats.total_millis, 1000);

    // Wall clock jumps backward 2 hours while playing continuously (plane/NTP): must NOT split session.
    let jumped_back = StatsClock::anchored(t0 - 2 * 3600 * 1000, 0.5, TimeZoneRule::FixedOffset(0));
    let out = tracker.update(
        &mut stats,
        &jumped_back,
        10.5,
        Some(("b1", "Book One")),
        true,
        true,
        10.5,
        1.0,
    );
    assert!(!out.session_started);
    assert_eq!(stats.sessions, 1);
    assert_eq!(stats.total_millis, 11_000);
    let session = stats.recent_sessions.last().unwrap();
    assert!(session.ended_at_ms >= session.started_at_ms);

    // Pause, then wall clock is 3 hours BEFORE last_active_ms -> resuming starts a new session.
    tracker.update(
        &mut stats,
        &jumped_back,
        10.5,
        Some(("b1", "Book One")),
        false,
        false,
        10.5,
        1.0,
    );
    let huge_backward = StatsClock::fixed(t0 - 5 * 3600 * 1000, TimeZoneRule::FixedOffset(0));
    let out = tracker.update(
        &mut stats,
        &huge_backward,
        11.0,
        Some(("b1", "Book One")),
        true,
        true,
        11.0,
        1.0,
    );
    assert!(out.session_started);
    assert_eq!(stats.sessions, 2);

    // Unavailable RTC still counts total_millis without inventing 1970-01-01 days.
    let unavailable = StatsClock::unavailable();
    tracker.update(
        &mut stats,
        &unavailable,
        16.0,
        Some(("b1", "Book One")),
        true,
        true,
        16.0,
        1.0,
    );
    assert_eq!(stats.total_millis, 16_000);
    assert!(
        !stats
            .daily
            .contains_key(&CalendarDate::new(1970, 1, 1).unwrap())
    );
}

#[test]
fn acceptance_midnight_missed_day_speed_2x_book_switch_and_restart_without_duplicates() {
    let mut books = demo_books_tagged_as_demo();
    books[0].duration = 3600.0;
    books[0].position = 0.0;
    books[1].duration = 3600.0;
    books[1].position = 0.0;
    let first_id = books[0].id.clone();
    let second_id = books[1].id.clone();

    let mut state = isolated_state(books);
    let temp = std::env::temp_dir().join(format!("oa-stats-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).unwrap();
    let prefs_path = temp.join("prefs.json");
    state.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));

    // Start at 2026-12-19 23:58:00 (+01:00).
    let offset = 3600;
    let t_start = local_ms(2026, 12, 19, 23, 58, 0, offset);
    state.set_stats_clock_for_test(StatsClock::anchored(
        t_start,
        0.0,
        TimeZoneRule::FixedOffset(offset),
    ));
    let mut app = TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();

    // 1. Fresh book start via `play_book` must start session #1 immediately.
    let play_1 = first_id.clone();
    app.runtime_mut()
        .update(move |s, tx| s.play_book(&play_1, Some(0.0), tx));
    assert_eq!(app.state().stats.sessions, 1);

    // 2. Play 4 minutes across midnight (23:58 -> 00:02) at 2x speed!
    // Media position advances 480s (8 minutes), real listening time is 240s (4 minutes).
    app.runtime_mut().update(|s, tx| {
        s.player.set_rate(2.0);
        s.playback_changed(tx);
    });
    app.advance(241.0);

    let d19 = CalendarDate::new(2026, 12, 19).unwrap();
    let d20 = CalendarDate::new(2026, 12, 20).unwrap();
    let d21 = CalendarDate::new(2026, 12, 21).unwrap();
    let d22 = CalendarDate::new(2026, 12, 22).unwrap();

    assert!(
        (app.state().player.position() - 482.0).abs() < 3.0,
        "2x speed advances media ~482s, got {}",
        app.state().player.position()
    );
    assert!(
        (240..=242).contains(&app.state().stats.total_seconds()),
        "2x speed counts ~241s wall listening, got {}",
        app.state().stats.total_seconds()
    );
    assert_eq!(app.state().stats.total_minutes, 4);
    assert!(app.state().stats.day_seconds(d19) >= 119);
    assert!(app.state().stats.day_seconds(d20) >= 120);
    assert_eq!(app.state().current_streak_days(), 2);
    assert_eq!(app.state().stats.sessions, 1);

    // 3. Pause via toggle_play, advance 30 seconds while paused (must add 0 listening), then resume -> same session!
    let secs_before_pause = app.state().stats.total_seconds();
    app.runtime_mut().update(|s, tx| s.toggle_play(tx));
    assert!(!app.state().player.is_playing());
    app.advance(30.0);
    assert_eq!(app.state().stats.total_seconds(), secs_before_pause);

    app.runtime_mut().update(|s, tx| s.toggle_play(tx));
    assert_eq!(
        app.state().stats.sessions,
        1,
        "brief pause/resume on same book stays one session"
    );

    // Listen 10s, then skip forward with Right arrow: skips must not inflate listening time.
    app.advance(10.0);
    let secs_before_skip = app.state().stats.total_seconds();
    app.press_key(Key::Right);
    assert!((secs_before_skip..=secs_before_skip + 1).contains(&app.state().stats.total_seconds()));

    // 4. Start a new title -> increments sessions to 2.
    let play_2 = second_id.clone();
    app.runtime_mut()
        .update(move |s, tx| s.play_book(&play_2, Some(0.0), tx));
    assert_eq!(app.state().stats.sessions, 2);
    app.advance(25.0);
    app.runtime_mut().update(|s, tx| s.toggle_play(tx));

    let total_millis_before_restart = app.state().stats.total_millis;
    let sessions_before_restart = app.state().stats.sessions;
    assert!(total_millis_before_restart >= 274_000);

    // 5. Persist via on_close and reload into a fresh State -> sub-minute seconds preserved, no duplicates.
    app.runtime_mut().update(|s, _| s.on_close());
    let reopened_prefs = hobel::prefs::Prefs::at(&prefs_path);
    let saved_settings: serde_json::Value = reopened_prefs.get("settings").expect("saved settings");
    let loaded_stats: ListeningStats =
        serde_json::from_value(saved_settings["stats"].clone()).expect("deserialized stats");
    assert_eq!(loaded_stats.total_millis, total_millis_before_restart);
    assert_eq!(loaded_stats.sessions, sessions_before_restart);
    assert_eq!(loaded_stats.streak_on(d20), 2);
    assert_eq!(loaded_stats.streak_on(d21), 2);
    // Missed Dec 21 completely -> broken on Dec 22!
    assert_eq!(loaded_stats.streak_on(d22), 0);

    // Simulate reload on Dec 22 after missing Dec 21, and resuming Book 2 -> new session (#3) and 1-day streak.
    let mut reloaded = isolated_state(demo_books_tagged_as_demo());
    reloaded.stats = loaded_stats;
    reloaded.stats.reconcile_after_load(Some(d22));
    assert_eq!(reloaded.stats.streak_days, 0);
    assert_eq!(reloaded.stats.longest_streak_days, 2);
    reloaded.set_stats_clock_for_test(StatsClock::anchored(
        local_ms(2026, 12, 22, 9, 0, 0, offset),
        0.0,
        TimeZoneRule::FixedOffset(offset),
    ));
    let mut app2 = TestApp::from_app(App::new(spec()).init(move || reloaded));
    app2.settle();
    app2.runtime_mut()
        .update(move |s, tx| s.play_book(&second_id, Some(25.0), tx));
    assert_eq!(app2.state().stats.sessions, 3);
    assert_eq!(app2.state().current_streak_days(), 1);
    assert_eq!(app2.state().stats.total_millis, total_millis_before_restart);

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn natural_book_end_and_long_pause_gap_handle_sessions_and_final_seconds() {
    let mut books = demo_books_tagged_as_demo();
    books[0].duration = 12.0;
    books[0].position = 0.0;
    let book_id = books[0].id.clone();

    let mut state = isolated_state(books);
    let t0 = local_ms(2026, 12, 20, 15, 0, 0, 0);
    state.set_stats_clock_for_test(StatsClock::anchored(t0, 0.0, TimeZoneRule::FixedOffset(0)));
    let mut app = TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();

    let play = book_id.clone();
    app.runtime_mut()
        .update(move |s, tx| s.play_book(&play, Some(2.0), tx));
    assert_eq!(app.state().stats.sessions, 1);

    // Advance 15s on a 10s remaining book: book ends naturally at 12.0s after 10s of listening!
    // Final seconds up to natural end must be credited, and the extra 5s after end must NOT.
    app.advance(15.0);
    assert!(!app.state().player.is_playing());
    assert_eq!(app.state().stats.total_seconds(), 10);

    // Jump wall clock past SESSION_GAP_MS (11 minutes) and replay the same book -> session #2.
    app.runtime_mut().update(move |s, tx| {
        let now = tx.clock();
        s.set_stats_clock_for_test(StatsClock::anchored(
            t0 + 11 * 60 * 1000,
            now,
            TimeZoneRule::FixedOffset(0),
        ));
        s.play_book(&book_id, Some(0.0), tx);
    });
    assert_eq!(app.state().stats.sessions, 2);
    app.advance(4.0);
    assert!(
        (13..=14).contains(&app.state().stats.total_seconds()),
        "expected ~14s total after 4s replay, got {}",
        app.state().stats.total_seconds()
    );
}

#[test]
fn demo_stats_stay_isolated_from_real_stats_and_legacy_stats_migrate() {
    // Legacy 0.1.15 JSON without `total_millis` or `daily`.
    let legacy_json = r#"{"total_minutes": 75, "streak_days": 1, "sessions": 4}"#;
    let mut legacy: ListeningStats = serde_json::from_str(legacy_json).unwrap();
    let today = CalendarDate::new(2026, 12, 20).unwrap();
    legacy.reconcile_after_load(Some(today));
    assert_eq!(legacy.total_millis, 75 * 60_000);
    assert_eq!(legacy.total_minutes, 75);
    assert_eq!(legacy.sessions, 4);
    assert_eq!(legacy.streak_days, 0);

    // Real user with 10 minutes & 2 sessions enters demo, plays, then leaves demo.
    let mut state = isolated_state(demo_books_tagged_as_demo());
    let temp = std::env::temp_dir().join(format!("oa-demo-iso-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).unwrap();
    let prefs_path = temp.join("prefs.json");
    state.attach_prefs_for_test(hobel::prefs::Prefs::at(&prefs_path));
    state.set_stats_clock_for_test(StatsClock::anchored(
        local_ms(2026, 12, 20, 10, 0, 0, 0),
        0.0,
        TimeZoneRule::FixedOffset(0),
    ));
    state.stats.total_millis = 10 * 60_000;
    state.stats.total_minutes = 10;
    state.stats.sessions = 2;
    state.stats.daily.insert(
        today,
        DayStats {
            millis: 10 * 60_000,
            sessions: 2,
        },
    );
    state.stats.refresh_streaks(today);
    let mut app = TestApp::from_app(App::new(spec()).init(move || state));
    app.settle();
    app.runtime_mut().update(|s, _| s.use_demo());
    assert!(app.state().demo_mode);
    assert_eq!(app.state().stats.total_minutes, 842);
    assert_eq!(app.state().stats.streak_days, 14);
    assert_eq!(app.state().stats.sessions, 29);

    // Play inside demo mode and flush storage: real prefs must NOT get demo stats.
    let demo_id = app.state().books[0].id.clone();
    app.runtime_mut()
        .update(move |s, tx| s.play_book(&demo_id, Some(0.0), tx));
    app.advance(65.0);
    app.runtime_mut().update(|s, _| s.on_close());
    assert_eq!(app.state().stats.total_minutes, 843);
    assert_eq!(app.state().stats.sessions, 30);

    let saved: serde_json::Value = hobel::prefs::Prefs::at(&prefs_path)
        .get("settings")
        .unwrap();
    let persisted: ListeningStats = serde_json::from_value(saved["stats"].clone()).unwrap();
    assert_eq!(persisted.total_minutes, 10);
    assert_eq!(persisted.sessions, 2);

    // Leaving demo restores real stats intact.
    app.runtime_mut().update(|s, _| s.leave_demo());
    assert!(!app.state().demo_mode);
    assert_eq!(app.state().stats.total_minutes, 10);
    assert_eq!(app.state().stats.sessions, 2);
    assert_eq!(app.state().current_streak_days(), 1);

    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn profile_stats_render_device_label_plurals_and_german_translations() {
    let mut state = isolated_state(demo_books_tagged_as_demo());
    let today = CalendarDate::new(2026, 12, 20).unwrap();
    state.set_stats_clock_for_test(StatsClock::fixed(
        local_ms(2026, 12, 20, 14, 0, 0, 0),
        TimeZoneRule::FixedOffset(0),
    ));
    state.stats.total_millis = 45_000;
    state.stats.total_minutes = 0;
    state.stats.sessions = 1;
    state.stats.daily.insert(
        today,
        DayStats {
            millis: 45_000,
            sessions: 1,
        },
    );
    state.stats.refresh_streaks(today);
    state.select_tab(crate::model::AppTab::Settings);

    let mut app = TestApp::phone(state, spec().view);
    app.settle();
    app.key("settings-listening-stats");
    assert!(app.find_text("Measured on this device").is_some());
    assert!(app.find_text("1 day streak").is_some());
    assert!(app.find_text("45s listened").is_some());
    assert!(app.find_text("1 session").is_some());
    assert!(app.find_text("Today: 45s").is_some());
    assert!(app.find_text("Best: 1 day").is_some());
    app.assert_a11y_guidelines();

    // Switch to German and check pluralized multi-day/multi-session formatting.
    app.runtime_mut().update(|s, _| {
        s.set_language(LanguageMode::German);
        s.stats.sessions = 2;
        s.stats.daily.insert(
            today.pred(),
            DayStats {
                millis: 3_600_000,
                sessions: 1,
            },
        );
        s.stats.total_millis = 3_645_000;
        s.stats.total_minutes = 60;
        s.stats.refresh_streaks(today);
    });
    app.settle();
    assert!(app.find_text("Auf diesem Gerät erfasst").is_some());
    assert!(app.find_text("2 Tage in Folge").is_some());
    assert!(app.find_text("2 Sitzungen").is_some());
    assert!(app.find_text("Rekord: 2 Tage").is_some());
    app.assert_a11y_guidelines();

    // Narrow 320px width check.
    let mut narrow_state = State::default();
    narrow_state.scene("settings");
    let mut narrow = TestApp::new((320.0, 600.0), narrow_state, spec().view);
    narrow.settle();
    narrow.key("settings-listening-stats");
    narrow.assert_a11y_guidelines();

    // Reset global locale so sibling tests start in English.
    crate::i18n::sync_locale(LanguageMode::English, &[]);
}
