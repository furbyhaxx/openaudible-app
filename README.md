# OpenAudible

OpenAudible is a Hobel app for browsing and listening to your Audiobookshelf library on Linux, Android, and the web. You can try the interface without an account: choose **Try Demo Library** on the sign-in screen.

```sh
cargo run -- --scene home
```

Run `cargo run` to sign in to a server. Open a book to read its synopsis or jump to a chapter. Select the mini-player to change playback speed, set a sleep timer, or bookmark your place. With a keyboard, Space plays or pauses and the Left and Right arrows skip back and forward.

To connect with an Audiobookshelf API key, choose **Use an API key** on the server form. Enter the server address and the key. The server identifies the account. Switching back to a password clears the key.

Use an audiobook library. Podcast playback and ebook reading are not supported yet. Demo playback uses a simulated clock, without audio. Choose **Leave demo** in Profile to return to your library.

On Android, use the media notification to pause or resume. The app pauses when Android reports an audio route disconnect. Secure-lock playback and physical headset disconnects still need device verification.

Tap **Download** on a book from an Audiobookshelf server to listen without internet. While a book streams, OpenAudible keeps the playing and the next track on the device (up to 1 GB); Profile › Downloads shows the space used and can clear it. A book that is both in a local folder and on a server shows once and plays from the local files.

For server books, OpenAudible checks your place when you return to the player and before playback. If another device changed it, choose **Continue** for its position or **Stay** for yours. The app saves your place when you leave or close it. Offline saves survive a restart and sync when you reconnect.

Turn off **Profile › Progress sync › Sync listening progress** to keep positions and finished marks on this device. This also cancels pending uploads. You can still stream and download books.

On Android, long-press the app icon for recent listening shortcuts. They use `openaudible://play?book=<id>` and only work for books available in the current library. On Android 12 and newer, **Wallpaper colors** under Profile › Appearance uses colors from your wallpaper.

Use **Sign out** to forget a login while keeping the source and unsent positions. **Sign in again** reconnects that account. **Remove** also deletes the source’s saved progress and downloaded files. Bookmarks and lists are stored locally. Progress sync does not upload clip edits or report listening time.

## Build and run

OpenAudible pins [Hobel](https://git.viitrium.io/nukular/hobel) in `Cargo.toml`. Use `hobel run` for desktop development with hot reload, or `hobel run -d android` with an Android device or emulator connected. The Android emulator uses `http://10.0.2.2:13378` to reach a local development server on the host.

Set up Git credentials for `git.viitrium.io` before the first build. If Cargo cannot use your credentials, set `CARGO_NET_GIT_FETCH_WITH_CLI=true`.

Run `bash scripts/owned-deps.sh --install` once per clone with Git that supports `git hook list` and GNU `timeout`. On `dev`, checkout, merge, history rewrites and pre-commit check owned HTTPS Git dependencies in `Cargo.lock` against upstream `dev` or the default branch. Run `bash scripts/owned-deps.sh` to check manually. Warnings never block Git. See `AGENTS.md` for the update and feature planning rules.

For the web, run `just web-bundle`. Serve `target/web` at the root of an HTTPS or localhost origin. Keep `oa-media-sw.js` next to `index.html` and proxy the Audiobookshelf API and login through the same origin. The service worker adds authentication to audio requests. If the browser blocks it, playback cannot start. After the worker is ready, browsers with private file storage can pin audio. Keep the tab open until **Downloaded** appears. Reload the same origin offline to play it. Retry after a dropped connection to continue a partial transfer. Browser storage can be evicted. Clearing site data removes the books and any unsent positions.

Preferences and bookmarks are stored locally. On Linux and Android, OpenAudible stores the sign-in token in the system credential store when available. On the web, sign in again after reloading.

## Test and preview

```sh
HOBEL_PAINT_KEEP_STRICT=1 cargo test
hobel audit .
cargo run -- --scene now-playing --size 390x844 --scale 1 --snap player.png
```

Scenes: `demo`, `home`, `library`, `detail`, `now-playing`, `settings`. The live integration test uses `OPENAUDIBLE_TEST_SERVER`, `OPENAUDIBLE_TEST_USERNAME`, and `OPENAUDIBLE_TEST_PASSWORD`; without the password it skips the server request. For unattended development login, set `OPENAUDIBLE_AUTO_LOGIN=1` and pass the dev account password through `OPENAUDIBLE_PASSWORD`.

### Disposable Audiobookshelf server

With Docker and FFmpeg available, run these commands from the checkout. The lab generates its own audio and users. Keep `session.env` private.

```sh
bash scripts/qa-lab.sh up
source "$(bash scripts/qa-lab.sh env-file)"
OPENAUDIBLE_REQUIRE_LIVE=1 cargo test
bash scripts/qa-lab.sh web target/web
bash scripts/qa-lab.sh down "$OA_QA_RUN"
```

Use `OPENAUDIBLE_TEST_LIBRARY` for a local directory and `OPENAUDIBLE_TEST_SERVER_LIBRARY` for the server library name. Local and server copies that match appear once. For example, six matching local titles plus 54 server titles give 54 rows.

Debug builds only check for updates against a local fixture endpoint. Run `bash scripts/qa-lab.sh updates "$OA_QA_RUN_DIR/updates"` and set `OPENAUDIBLE_UPDATE_API_URL="$OPENAUDIBLE_UPDATE_API_URL_BASE/good/latest"` before launching. The generated packages are for download tests only. Release builds use GitHub. Android opens the installer only when you tap **Update**. On desktop, automatic mode applies a staged update on close.
