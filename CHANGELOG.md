# Changelog

## [Unreleased]

## [0.1.13] - 2026-12-19

### Added

- Android 12 and newer: turn on **Wallpaper colors** under Profile › Appearance to use the colors of your wallpaper.
- Android launcher shortcuts: long-press the OpenAudible icon to resume the book you are playing or another book in progress.
- Tap the narrator on a book page to see all books they read.
- Password managers can fill the server address, username and password when you sign in.
- With a keyboard, Space plays or pauses and the Left and Right arrows skip back and forward.

### Changed

- OpenAudible is built on Hobel v0.0.20.
- Android touch scrolling stretches at the edges instead of bouncing past them.
- High-contrast system colors now apply everywhere in the app.
- Author and narrator line up on the book page.
- Row dividers stay sharp at every screen scale.
- While a book plays, the screen outside the player redraws only when the minutes left or the progress bar change. This saves battery.

## [0.1.12] - 2026-12-13

### Changed

- Android waits for you to tap Update before opening the installer. Choose Skip to ignore that version.
- Book cards no longer draw blurred shadows behind covers.

### Fixed

- Android now handles Play, Pause and audio output disconnections without waiting for the phone to unlock.
- The Android lock screen updates when a track ends, including when the next track starts automatically.
- Large cover images now appear as thumbnails.
- A playback error only hides a local file if a second check confirms it has no playable audio.
