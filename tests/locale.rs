use hobel::test::TestApp;
use open_audible::{
    State,
    api::{Client, Error},
    i18n::LanguageMode,
    spec, tf, tp,
};

#[test]
fn language_change_updates_existing_errors_counts_and_player_semantics() {
    let address = Client::new("ftp://invalid.example").err().unwrap();
    let denied = Error::Http(401);
    for (language, speed, sessions, streak, queued, url, login) in [
        (
            LanguageMode::German,
            "1,00×",
            ["0 Sitzungen", "1 Sitzung", "2 Sitzungen"],
            ["0 Tage in Folge", "1 Tag in Folge", "2 Tage in Folge"],
            "in Warteschlange",
            "vollständige",
            "abgelehnt",
        ),
        (
            LanguageMode::English,
            "1.00×",
            ["0 sessions", "1 session", "2 sessions"],
            ["0 days in a row", "1 day streak", "2 days in a row"],
            "queued",
            "full HTTP",
            "rejected",
        ),
    ] {
        open_audible::i18n::sync_locale(language, &[]);
        assert!(address.to_string().contains(url));
        assert!(denied.to_string().contains(login));
        for n in 0..=2 {
            assert_eq!(tp!("settings.stats_sessions", n), sessions[n]);
            assert_eq!(tp!("count.streak", n), streak[n]);
            assert_eq!(tf!("count.queued","count"=>n), format!("{n} {queued}"));
        }
        let mut current = State::default();
        current.scene("now-playing");
        current.language_mode = language;
        open_audible::i18n::sync_locale(language, &[]);
        let mut app = TestApp::phone(current, spec().view);
        app.settle();
        assert!(
            app.runtime()
                .accessibility_json()
                .to_string()
                .contains(speed)
        );
    }
}
