# Disposable Linux Desktop QA · 2026-12-20

Linux x86_64 debug build (`target/debug/open-audible`, `HOST_GLIBC=1`) run inside disposable Docker sessions (`open-audible-desktop:qa-desktopqa` built from `scripts/qa-desktop.Dockerfile` and `scripts/qa-desktop.sh`, leaving preinstalled `open-audible-desktop:trixie` untouched) at `1280x800` Xvfb with PulseAudio (`auto_null`), GNOME Keyring (`secret-tool`), `xdg-desktop-portal-gtk`, and Orca (`speech-dispatcher-espeak-ng`).

## Changes verified

- `scripts/qa-desktop.Dockerfile`: added `socat` and pre-created `/session` (`1000:1000`, mode `0700`) so opt-in `DESKTOP_SESSION` volumes initialize with user ownership.
- `scripts/qa-desktop.sh`:
  - Added `DESKTOP_IMAGE` override (defaults to `open-audible-desktop:trixie`) and `DESKTOP_SESSION=<name>` persistent Docker volume (`oa-desktop-session-<name>`) with `session-rm <name>` cleanup, preserving `.keyring-pass` across container restarts while resetting `$XDG_RUNTIME_DIR` on boot.
  - Added explicit `QA_LAB=1` / `QA_LAB_RUN=<run-id|current>` opt-in that validates the `qa-lab.sh` run ID, `.oa-qa-run` marker, `run.env`, active port lease (`!= 13378`), running container label `openaudible.qa.run=<run-id>`, and `/status` health before bridging ONLY a private `0700`-scoped Unix socket (`/run/qa-abs.sock`) to `127.0.0.1:<leased-port>` while keeping `--network none`. Sets `GIO_USE_NETWORK_MONITOR=base` inside the container only when opted in so `xdg-desktop-portal`'s `NetworkMonitor` reports `connectivity: 4` (`online: true`) instead of netlink offline.
  - Added `ORCA_DEBUG=1` to write and flush `/session/orca-debug.log` on clean exit.

## Isolation matrix (`qa-lab` run `oa-qa-211833-e6249f`, leased port `27977`)

| Mode | Interfaces | `qa-lab` ABS (`127.0.0.1:27977`) | `abs-openaudible-dev` (`127.0.0.1:13378`) | Host `:8080`, LAN (`10.0.55.50`), WAN (`1.1.1.1:80`) | `NetworkMonitor.GetStatus` | Secrets leaked in container env |
|---|---|---|---|---|---|---|
| Default (no opt-in) | `lo` only | Blocked (`Connection refused`) | Blocked (`Connection refused`) | Blocked (`Connection refused` / `Network is unreachable`) | `available: false, connectivity: 1` | None |
| Invalid opt-in (`bad-run`, missing run) | — | Rejected before container start (exit 2) | Rejected | Rejected | — | — |
| Opt-in (`QA_LAB_RUN`, even with `OA_QA_ABS_PORT=13378` env override) | `lo` only (`--network none`) | **200 OK** (`ABS 2.38.0`) | Blocked (`Connection refused`) | Blocked (`Connection refused` / `Network is unreachable`) | `available: true, connectivity: 4` | None (`OPENAUDIBLE_TEST_PASSWORD` absent) |

## End-to-end checks

| Area | Check | Observed |
|---|---|---|
| Real login (`B-0009`, `B-0011`) | Sign in via UI as `qa-a` to `http://127.0.0.1:27977` inside `QA_LAB_RUN`, select `QA Audiobooks` from two libraries (`QA Audiobooks`, `Kids Audiobooks`), confirm `Start Listening` | **pass**: `Connected "QA Lab" (6 audiobooks)` toast and all library titles rendered. `secret-tool search --all xdg:schema dev.hobel.Credential` confirmed `attribute.account = qa-a` and `attribute.service = dev.rune.openaudible.server.<id>` stored in GNOME Keyring. Clean `alt+F4` exit `0`. |
| Cold restart with keyring (`B-0009`) | Launch brand-new container with same `DESKTOP_SESSION` and `QA_LAB_RUN`, no password or `OPENAUDIBLE_AUTO_LOGIN` env | **pass**: `gnome-keyring-daemon` unlocked `login.keyring`; OpenAudible skipped onboarding, authenticated from GNOME Keyring, loaded `QA Audiobooks`, and rendered Home/Library directly. Clean `alt+F4` exit `0`. |
| Streaming playback & ABS sync (`B-0047`, `B-0084`) | Play `QA Chaptered With Art` (`Chapter One`, 440 Hz tone) with `speech-dispatcher-espeak-ng` sink-input muted; capture `auto_null.monitor` (`parec`, 16 kHz s16le mono), then pause via `Space` and re-capture | **pass** (virtual sink): PulseAudio sink-input #3 (`float32le 1ch 22050Hz`) active; playing RMS `0.088356`, estimated `439.6 Hz` (`31411` samples); paused RMS `0.000000`, `0.0 Hz` (`23611` samples). ABS `/api/me` and `/api/me/listening-sessions` readback confirmed `QA Chaptered With Art` session (`currentTime: 2.999002266`, `timeListening: 2.972611005`). |
| Orca focus announcements (`B-0070`) | Launch with `ORCA_DEBUG=1`, activate window, switch tabs (`Home`, `Library`, `Search`, `Profile`), press `Tab`, open `Now Playing`, toggle `Space`, press `Tab` / `Shift+Tab`, close cleanly | **partial pass**: Orca spoke `'OpenAudible frame'`, `'Syncing QA Lab…. 1 loaded so far'`, `'Home page tab.'`, `'Library page tab.'`, `'Search page tab.'`, `'Profile page tab.'`, `'Search library button.'`, `'Refresh library button.'`, `'Loading chapters'`, `'Now Playing dialog QA Chaptered With Art'`, `'Pause button.'` → `'Play button.'`, and `'Playback position slider 5 27 percent.'` ↔ `'Play button.'`. **Gaps observed** (pre-existing in views): Welcome `choice_card` buttons and most secondary `Now Playing` controls (`Chapters`, `Clips & Notes`, `Skip`, `Speed`, `Car Mode`, `Timer`, `+ Clip`) lack `.focusable(true)` (`ATSPI_STATE_FOCUSABLE` absent), so `Tab` does not visit them. |

## Verified final smoke commands

```sh
bash -n scripts/qa-desktop.sh
bash scripts/qa-lab.sh up
eval "$(bash scripts/qa-lab.sh env)"   # provides OA_QA_RUN; keep secrets private
DESKTOP_IMAGE=open-audible-desktop:qa-desktopqa bash scripts/qa-desktop.sh build
setpriv --no-new-privs kache targets lease -- cargo build
setpriv --no-new-privs kache targets lease -- env \
  DESKTOP_IMAGE=open-audible-desktop:qa-desktopqa \
  DESKTOP_NAME=oa-desktop-smoke \
  DESKTOP_SESSION=oa-smoke \
  QA_LAB_RUN="$OA_QA_RUN" \
  HOST_GLIBC=1 \
  ORCA_DEBUG=1 \
  bash scripts/qa-desktop.sh run target/debug/open-audible
bash scripts/qa-desktop.sh session-rm oa-smoke
bash scripts/qa-lab.sh down "$OA_QA_RUN"
```
