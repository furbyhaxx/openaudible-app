#![deny(unsafe_code)]

pub mod api;
pub mod downloads;
#[macro_use]
pub mod i18n;
pub mod library_db;
pub mod local;
pub mod model;
pub mod playable;
pub mod player;
pub mod reader;
pub mod receiver;
pub mod sources;
pub mod state;
pub mod stats;
mod theme;
pub mod updater;
mod views;

use hobel::{App, AppSpec};
pub use state::State;

pub fn spec() -> AppSpec<State> {
    AppSpec {
        min_size: Some((340.0, 480.0)),
        setup: Some(State::setup),
        poll: Some(State::poll),
        on_key: Some(State::on_key),
        scenes: &[
            ("demo", |s| s.scene("home")),
            ("home", |s| s.scene("home")),
            ("home-de", |s| s.scene("home-de")),
            ("onboarding-welcome", |s| s.scene("onboarding-welcome")),
            ("onboarding-local", |s| s.scene("onboarding-local")),
            ("onboarding-server", |s| s.scene("onboarding-server")),
            ("onboarding-ready", |s| s.scene("onboarding-ready")),
            ("sources-settings", |s| s.scene("sources-settings")),
            ("library", |s| s.scene("library")),
            ("library-listen", |s| s.scene("library-listen")),
            ("library-books", |s| s.scene("library-books")),
            ("library-grid", |s| s.scene("library-grid")),
            ("library-lists", |s| s.scene("library-lists")),
            ("sort-sheet", |s| s.scene("sort-sheet")),
            ("detail", |s| s.scene("detail")),
            ("now-playing", |s| s.scene("now-playing")),
            ("chapters-queue", |s| s.scene("chapters-queue")),
            ("car-mode", |s| s.scene("car-mode")),
            ("settings", |s| s.scene("settings")),
        ],
        ..AppSpec::new("OpenAudible", (1080.0, 800.0), State::default, views::view)
    }
}

pub fn start() {
    let app = App::new(spec())
        .on_visibility(|state, visible, _| state.on_visibility(visible))
        .on_open_url(|state, url, tx| state.open_link(url, tx))
        .on_close(|state, _| state.on_close())
        .on_quit(|state, _| state.on_close());
    let handle = app.handle();
    app.on_ready(move |_| {
        let handle = handle.clone();
        handle.clone().update_if(move |state, tx| {
            state.on_ready(handle, tx);
            false
        });
    })
    .run();
}

hobel::android_main!(start);

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn web_start() {
    start();
}
