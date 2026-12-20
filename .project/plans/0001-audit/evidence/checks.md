# Isolated ABS 2.38.0 · 2026-12-20

These are intermediate builds. Repeat on the release candidate. No physical phone, receiver, vehicle or desktop audio device was attached for these checks.

- `b0e2c4ad`, Android API 37 x86_64 emulator, 1080×2400 at 420 dpi. Signed in by password and picked QA Audiobooks from [two libraries](picker.png). Downloaded [QA Chaptered With Art](book.png). `bash tests/android_playback.sh --focus` passed sleep, play, pause, focus loss and noisy-route checks. Force-stopped the app, stopped ABS and relaunched via the book link. The manifest had three chapters. Playback resumed at 5371 ms. With notifications denied, `cmd media_session dispatch next` from chapter two reached [Chapter Three](coldnext.png) at 40000 ms, playing. Paused at 40439 ms. This proves session state, not audible output. The Up Next label clipped.
- `b0e2c4ad`, Linux private display 1920×1080: [welcome](desk.png). Pointer automation did not advance. Stopping the compositor before closing the app caused a broken pipe and SIGSEGV. Desktop interaction and orderly shutdown remain unverified.
- `f300cf15`, Linux native tests: 173 passed across the library and integration binaries, including live ABS tests after restarting the server. Tested API key identity for qa-b and invalid credentials. The wasm library check passed.
- Browser offline candidate based on `f300cf15`, Chrome at 390×844, same-origin loopback proxy: signed in, selected the six-title QA library, downloaded the chaptered title (HTTP 206), reloaded offline and resumed at Chapter Three. The [offline view](web2-offline.png) shows Pause and the current chapter. This run predates splitting large tracks into chunk files.

## Combined build `9d3fa857` · 2026-12-20

Isolated ABS 2.38.0, QA Audiobooks, English, light theme. Android was an API 37 x86_64 emulator, 1080×2400 at 420 dpi. Linux used the debug binary on a private Wayland display. Chrome used the release bundle on the same loopback origin as ABS. Times below come from media session state, the player or the server, not from listening to the output.

`HOBEL_PAINT_KEEP_STRICT=1 RUST_TEST_THREADS=1 cargo test --tests --lib --no-fail-fast` with required live configuration passed 335 tests. The receiver tests emitted an XCB connection warning. The three focused live selectors each executed one test after correcting the offline selector. The download test now waits for the published recency timestamp before removing its directory. The wasm library check, release web bundle, desktop build, x86_64 debug APK, arm64 release APK and `hobel audit .` passed.

| Item | Platform and state | Expected | Observed | Evidence |
|---|---|---|---|---|
| B-0061 | Linux, 390×844, no output device | Explain failure without claiming playback | **pass**: both players show No audio output. PulseAudio refused the connection and ALSA found no card. | [Full player](handoff-missingfull.webp) |
| B-0018 | Linux, 390×844, paused in chapter two | Next updates the server | **pass**: ABS moved from 20 to 40 seconds. | Progress readback |
| B-0015 | Android, debug over debug, same version | Keep account and progress | **pass**: `adb install -r` retained the first install time and title. Resume published Chapter Three at 40000 ms. | [Home](handoff-upgr.webp) |
| B-0018 | Android, remote finish pending | Previous twice changes Stay to 00:00 | **pass**: Stay at 00:00 cleared finished on ABS. Pause saved 8.559 seconds. | [Conflict](handoff-apos.webp) |
| B-0084 | Chrome, 390×844, fresh login and pause | Resume from Android and report elapsed time | **pass**: session request returned 200. ABS advanced to 10.772 seconds. | [Paused](handoff-webpaused.webp) |
| B-0018 | Linux, 390×844, refresh | Show Chrome's position | **pass**: Chapter One, 00:10. Orderly window close exited 0. Hobel logged a 41 ms main-thread update. | [Player](handoff-lback.webp) |
| B-0088 | Chrome, 390×844, chaptered title | Pin, reload offline, resume | **pass**: 206 without query parameters, Downloaded and Pause visible offline. | [Offline](handoff-browser.webp) |
| B-0045 | Android, asleep, QA Two Tracks | Advance, stop, replay, pause on noisy broadcast | **pass**: High at 8024 ms, replay from 16048 to 0 ms, paused after broadcast. | `tests/android_playback.sh --advance --title 'QA Two Tracks'` |
| B-0045 | Android, asleep, QA Single Tone | Stop and replay | **pass**: replay from 10000 to 0 ms. The first tap during list reorder missed the row. Repeated after the list settled. | `tests/android_playback.sh --track-end --title 'QA Single Tone'` |
| B-0081 | Android arm64 release | Signed and free of lab URLs | **pass**: `apksigner verify`, merged manifest contains both media services, artifact scan clean. Packaging emitted R8 Kotlin metadata warnings. | `scripts/qa-artifact-scan.py` |
| B-0082 | Linux, loopback fixtures | Serve private update cases | **pass**: update server self-check, 15 scenarios. Installer behavior not covered. | `scripts/qa-lab.sh updates` |
| B-0043 | Android, actual focus denial | Wait for the platform grant | **blocked**: the pinned Hobel service ignores the return value of `requestAudioFocus`. Injected focus events test only the app side. | `HobelMediaService.kt:464` |
| B-0045 | Android arm64, locked and routed | Verify output on wired and Bluetooth devices | **blocked**: no authorized handset attached. | ADB device inventory |
| B-0093 | Physical receiver and car | Verify controls, routing and return | **blocked**: no assigned equipment. | No physical result |

**Not run on this build:** the released 0.1.15 upgrade with interrupted migration, reverse and merged handoffs, sync-off circuit, live identity provider, full installer flow and remaining combinations of device, layout, language, theme, failure and assistive technology. Unlisted scenarios remain open.

## Disposable desktop · 2026-12-20 · `e850284c`

Linux x86_64 debug build on devsrv01, Docker `open-audible-desktop:trixie`, 1280×800 Xvfb display, English, light. Reproduce with the Linux desktop instructions in `README.md`.

| Scope | Check | Observed |
|---|---|---|
| B-0052 | Browse from onboarding using the GTK portal | **pass**: [Books returned](desktop-finalfolder.webp), one generated WAV scanned. |
| B-0047 | Mute the speech stream, play a 440 Hz WAV and pause | **pass** for virtual output: [Play changed to Pause](desktop-finalplay.webp). PulseAudio `auto_null.monitor`, signed 16-bit mono at 16 kHz: 439 Hz estimate, RMS 0.141427 playing and 0 paused. No speaker or hardware route tested. |
| B-0009 | Separate `secret-tool` processes store, look up and clear a disposable value | **pass** for Secret Service availability. Account restoration after app restart still needs a connected lab. |
| B-0070 | Tab twice with Orca active, before playing any book | **pass** for service activation: AT-SPI listed the app and Orca. Speech Dispatcher used eSpeak NG. Four seconds of monitor capture had RMS 0.058369. Exact spoken labels and order remain unverified. |

Hobel backlog at `58ee4e6cc`: B-0042 focus result, B-0043 interruption acknowledgement, B-0044 metadata clock and B-0045 system bar icon contrast. These are framework IDs, separate from this plan’s numbering.
