# Changelog

## [Unreleased]

## [0.1.16] - 2026-12-20

### Added

- Save books in supported browsers and resume after an offline reload.
- Browse podcast episodes, series in reading order and individual narrators. Manage Audiobookshelf collections, playlists, public shares and RSS feeds.
- Sync listening sessions and optionally clip titles and times. Hide a book from Continue on one device or reset progress with confirmation.
- Review server metadata edits, upload files and manage libraries with a permitted account.
- Jump between files independently of chapters, extend the sleep timer and see local listening time and streaks.
- Read EPUB, PDF, CBZ and CBR books. Keep your reading place separate from audiobook progress.
- Send server audio to a UPnP/DLNA receiver and browse the library from Android Auto.

### Fixed

- Finished books stop at the end without seeking past the last audio packet. Press Play to restart from the first chapter.
- Browser downloads now report expired sessions and unavailable storage. Removing an account clears incomplete downloads as well as finished ones.
- Resume a paused server book without closing its listening session. Choosing Stay keeps a nonzero position when clearing a remote finish. Tab now reaches the source choices and secondary player controls.
- Android waits for audio focus before playback, keeps the lock-screen clock steady when artwork changes and matches system bar icons to the app theme.
- When a media key changes chapters during a sync conflict, Stay shows the new position. The player reports when no audio output is available.
- Choose one or more server libraries, sign out without removing the source, and reconnect an existing account.
- Browser audio and cover requests keep credentials out of URLs. Web bundles now require the media worker.
- Downloaded books keep their chapters after restart. Interrupted downloads validate the server’s range response before appending bytes.
- Edit individual clips, undo list removals, filter the library by metadata and search descriptions and chapters.
- The player adapts to short landscape windows. Text follows the system size, with large titles capped at 130%. Theme colors adjust for contrast and reduced transparency.
- Android updates require a tap and a compatible APK. A failed update check keeps an intact staged download available.
- Screen readers no longer reach the list behind an open book page. Speed, sleep timer, skip buttons, book rows, clips and the sort choice say their value, and the panel close button names the panel. Pull to refresh no longer shares the name of the Refresh library button.

## [0.1.15] - 2026-12-20

- Choose between your place on this device and a different position on Audiobookshelf before resuming. The prompt names the other device when a listening session matches.
- Positions are saved when you leave or close the app. Offline saves survive restarts and check for changes on the server before uploading.
- Turn off **Sync listening progress** in Profile to keep listening positions and finished marks on this device.
- The sleep timer checks for expiry while the screen is locked. A timer in minutes continues across queued books. At the end of the last chapter or the book, an expired timer stops the queue.

## [0.1.14] - 2026-12-19

### Added

- Download Audiobookshelf books to listen without internet: tap **Download** on a book page or in its menu. Downloads continue where they stopped after a dropped connection and wait for Wi-Fi unless you allow mobile data under Profile › Downloads.
- While a book streams, OpenAudible keeps the playing and the next track on the device, so playback no longer waits for the network. This listening cache stays under 1 GB and drops the books you played longest ago first.
- Downloaded books show and play when the server is offline. Listening progress saved offline reaches the server once you are back online.
- A book that is in a local folder and on the server shows once, as the local copy. Books match on title, length, author and language. When the local files are gone, the server copy plays instead.

### Fixed

- Books you stop during the closing song or credits now count as finished (within 5% of the end, at most 3 minutes). Audiobookshelf uses the same rule.
- Replaying a finished book starts from the beginning and keeps it finished. Only **Mark as unfinished** clears it.
- Release builds no longer fill in the developer test server and account at sign-in.
- Saving the library index could fail when two saves overlapped.
- The setup summary counts each book once.

### Changed

- The player uses lighter text and thinner icons, and the skip seconds sit in the middle of their rings.
- Long narrator lists wrap on the book page.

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
