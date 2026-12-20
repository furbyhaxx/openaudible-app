# OpenAudible

OpenAudible is a Hobel app for browsing and listening to your Audiobookshelf library on Linux, Android, and the web. You can try the interface without an account: choose **Try Demo Library** on the sign-in screen.

```sh
cargo run -- --scene home
```

Run `cargo run` to sign in to a server. Open a book to read its synopsis or jump to a chapter. Select the mini-player to change playback speed, set a sleep timer, or bookmark your place. With a keyboard, Space plays or pauses and the Left and Right arrows skip back and forward.

To connect with an Audiobookshelf API key, choose **Use an API key** on the server form. Enter the server address and the key. The server identifies the account. Switching back to a password clears the key.

For OpenID Connect, enter the server address and choose the sign-in button the server provides. Finish in the browser. Android uses `openaudible://oauth`. Linux requests a callback on `127.0.0.1` with a temporary port. Allow the callback in the server’s OpenID settings. On the web, proxy `/status` and `/auth/` on the same origin and serve `/oidc-callback.html`. If the server rejects the callback, use a permitted password or API key.

For a root-hosted Audiobookshelf Docker server, set `ROUTER_BASE_PATH=` in the container environment. The default `/audiobookshelf` base path can reject the web callback at `/oidc-callback.html`.

Choose audiobook or podcast libraries. Open **Library › Podcasts** to browse shows and play or download an episode. On a server that allows subscriptions, preview a feed before adding it. Demo playback uses a simulated clock, without audio. Choose **Leave demo** in Profile to return to your library.

Open a book and choose **Read** for EPUB, PDF, CBZ or CBR. A companion ebook has its own place, separate from the audio. In the reader, use the arrow keys to turn pages or change chapters. Press Escape to go back. On the web, opening a server ebook requires a connection even if you downloaded the audio.

**Library › Lists** keeps local lists separate from server collections and playlists. Server lists are read-only offline. When another client changes a list, review the server copy before applying your edits.

On Android, use the media notification to pause or resume. The app pauses when Android reports an audio route disconnect. Secure-lock playback and physical headset disconnects still need device verification.

Tap **Download** on a server book to keep it offline. On Linux and Android, Profile separates downloads from the temporary listening cache. Clearing the cache leaves pinned books intact. Streaming caches the current and next file within a 1 GB budget. If the same book is in a local folder and on a server, it appears once and plays from the local files.

For server books, OpenAudible checks your place when you return to the player and before playback. If another device changed it, choose **Continue** for its position or **Stay** for yours. The app saves your place when you leave or close it. Offline saves survive a restart and sync when you reconnect.

Turn off **Profile › Progress sync › Sync listening progress** to keep positions and finished marks on this device. This also cancels pending uploads. You can still stream and download books.

On Android, long-press the app icon for recent listening shortcuts. They use `openaudible://play?book=<id>` and only work for books available in the current library. On Android 12 and newer, **Wallpaper colors** under Profile › Appearance uses colors from your wallpaper.

Use **Sign out** to forget a login while keeping the source and unsent positions. **Sign in again** reconnects that account. **Remove** also deletes the source’s saved progress and downloaded files.

## Playback and sharing

- To play a server book on a UPnP/DLNA receiver, open **Audio Output** in the player. Choose a receiver or enter its device description URL. The receiver must be able to reach your server. It gets a temporary link that works without a password until the session closes. Receivers play at normal speed. Browsers require a same-origin receiver or one that allows cross-origin requests.
- Android Auto can browse the library and control playback. Set up your sources on the phone first. Physical vehicle controls remain unverified. CarPlay is unavailable.
- In Book Options, hide a title from Continue on this device without changing its position. Use the same menu to show it again. **Reset progress** asks before returning to zero. Clips stay in place.
- Progress sync reports listening sessions to Audiobookshelf. Profile shows listening time, sessions and day streaks measured on this device. In Clips, enable **Sync clips with Audiobookshelf** separately to share times and titles across devices. Notes stay local.
- File skips follow physical files. Chapter skips follow the book’s chapter list. Extend a running sleep timer manually, or enable motion reset on a supported browser. Extending during fade restores volume.
- **Share** offers a private link that requires sign-in. Anyone with a public share or RSS link can access its contents. Check expiry and download access before sharing. Revoke the link when you no longer want it to work.
- In Profile, **Manage server** opens the actions allowed by your account. Review metadata changes before saving. If the server copy changed, reload it before editing again. Uploads and library changes affect the server, unlike removing a source from this device.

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

## Linux desktop in Docker

Build the image once. Run a Linux binary in a disposable X11 session with its own PulseAudio monitor, GNOME Keyring, GTK file portal and Orca screen reader. The container has no network, host sound device or host session bus. Closing the app deletes the session, including its keyring.

```sh
bash scripts/qa-desktop.sh build
DESKTOP_NAME=oa-test HOST_GLIBC=1 bash scripts/qa-desktop.sh run target/debug/open-audible
```

Use `HOST_GLIBC=1` on x86_64 Arch when the executable needs a newer glibc than Debian 13 provides. It mounts the host loader and glibc libraries read-only for the app only. Omit it for binaries compatible with the image. On a managed target, keep the run under a target lease. Set `SIZE=1920x1080` to change the default 1280×800 display.

To test an account across restarts, start the isolated lab above and set `QA_LAB_RUN="$OA_QA_RUN" DESKTOP_SESSION=login` on each desktop run. Use the lab’s loopback server URL. The container can reach only that lab through a local socket. The named volume retains the keyring and its unlock secret. Use disposable credentials and remove it afterward with `bash scripts/qa-desktop.sh session-rm login`. Set `ORCA_DEBUG=1` to capture speech output in `/session/orca-debug.log`.

After **Desktop ready**, use another terminal to generate a book, inspect the window and move focus. Choose **Local Audiobook Folder → Browse Folder → Home → Books** to scan the tone.

```sh
docker exec oa-test mkdir -p Books/Example
docker exec oa-test sox -n -r 44100 -c 1 Books/Example/test.wav synth 60 sine 440 vol 0.2
docker exec oa-test sh -c 'scrot -o shot.png && cat shot.png' > desktop.png
docker exec oa-test xdotool key Tab
docker exec oa-test pactl list short sink-inputs
docker exec oa-test xdotool key alt+F4
```

Record the sink with `parec -d auto_null.monitor` inside the container. Mute the speech stream before measuring the test tone. The monitor proves decoded output, not physical speaker routing.
