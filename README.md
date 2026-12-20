# OpenAudible

OpenAudible is a Hobel app for browsing and listening to your Audiobookshelf library on Linux, Android, and the web. You can try the interface without an account: choose **Use Demo Library** on the sign-in screen.

```sh
cargo run -- --scene home
```

Run `cargo run` to sign in to a server. Open a book to read its synopsis or jump to a chapter. Select the mini-player to change playback speed, set a sleep timer, or bookmark your place. With a keyboard, Space plays or pauses and the Left and Right arrows skip back and forward.

On Android, you can pause and resume from the lock screen. The player advances to the next track while locked and shows Play when the book finishes and the queue is empty. Playback pauses when Android reports that wired or Bluetooth headphones or an external speaker disconnected. Press Play to resume.

Tap **Download** on a book from an Audiobookshelf server to listen without internet. While a book streams, OpenAudible keeps the playing and the next track on the device (up to 1 GB); Profile › Downloads shows the space used and can clear it. A book that is both in a local folder and on a server shows once and plays from the local files.

For server books, OpenAudible checks your place when you return to the player and before playback. If another device changed it, choose **Continue** for its position or **Stay** for yours. The app saves your place when you leave or close it. Offline saves survive a restart and sync when you reconnect.

Turn off **Profile › Progress sync › Sync listening progress** to keep positions and finished marks on this device. This also cancels pending uploads. You can still stream and download books.

Long-press the app icon to resume the playing book or another book in progress. These shortcuts open `openaudible://play?book=<id>` links. On Android 12 and newer, **Wallpaper colors** under Profile › Appearance colors the app from your wallpaper.

## Build and run

OpenAudible pins [Hobel](https://git.viitrium.io/nukular/hobel) in `Cargo.toml`. Use `hobel run` for desktop development with hot reload, or `hobel run -d android` with an Android device or emulator connected. The Android emulator uses `http://10.0.2.2:13378` to reach a local development server on the host.

Set up Git credentials for `git.viitrium.io` before the first build. If Cargo cannot use your credentials, set `CARGO_NET_GIT_FETCH_WITH_CLI=true`.

Run `bash scripts/owned-deps.sh --install` once per clone with Git that supports `git hook list` and GNU `timeout`. On `dev`, checkout, merge, history rewrites and pre-commit check owned HTTPS Git dependencies in `Cargo.lock` against upstream `dev` or the default branch. Run `bash scripts/owned-deps.sh` to check manually. Warnings never block Git. See `AGENTS.md` for the update and feature planning rules.

For the web, use `hobel run -d web` to preview and `hobel build web` to bundle. Serve the bundle from the Audiobookshelf origin or use a reverse proxy that routes the UI and Audiobookshelf API through the same origin. Stock Audiobookshelf does not allow cross-origin login, and an HTTPS page cannot fetch a plain HTTP server other than browser-permitted local addresses.

Preferences and bookmarks are stored locally. On Linux and Android, OpenAudible stores the sign-in token in the system credential store when available. On the web, sign in again after reloading.

## Test and preview

```sh
HOBEL_PAINT_KEEP_STRICT=1 cargo test
hobel audit .
cargo run -- --scene now-playing --size 390x844 --scale 1 --snap player.png
```

Scenes: `demo`, `home`, `library`, `detail`, `now-playing`, `settings`. The live integration test uses `OPENAUDIBLE_TEST_SERVER`, `OPENAUDIBLE_TEST_USERNAME`, and `OPENAUDIBLE_TEST_PASSWORD`; without the password it skips the server request. For unattended development login, set `OPENAUDIBLE_AUTO_LOGIN=1` and pass the dev account password through `OPENAUDIBLE_PASSWORD`.

### Real library for development

On devsrv01, `scripts/dev-library.sh` starts the Audiobookshelf dev server on port 13378 over the kids library on stor01 (account `dev`, password `openaudible-dev`). With `ANDROID_SERIAL` set, it also copies six small books from that library to `/sdcard/Audiobooks` on the emulator.

```sh
ANDROID_SERIAL=emulator-5554 scripts/dev-library.sh
OPENAUDIBLE_TEST_PASSWORD=openaudible-dev HOBEL_PAINT_KEEP_STRICT=1 cargo test
```

In the app, add **Local Audiobook Folder** › **Browse Folder** › `Audiobooks`, then **Audiobookshelf Server** with `http://10.0.2.2:13378`. The same books exist in both sources, so each appears twice.
