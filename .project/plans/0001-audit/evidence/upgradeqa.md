# Upgrade, Migration & Self-Updater QA Evidence (B-0015, B-0081, B-0082)

Date: 2026-12-20
Branch / commit under test: `test/oa-upgradeqa` (HEAD `7d7b497f61` + `47edf2a768` in `scripts/qa-lab-updates.py`)
Baseline tag: `v0.1.15` (commit `9b101189db`)
Isolated services: `scripts/qa-lab.sh` (`oa-qa-210947-c90e24`, loopback ABS 2.38.0 + local update fixture server; no public update URLs contacted)

## Summary Matrix

| Scope | Platform | Scenario | Expected | Observed |
|---|---|---|---|---|
| B-0015 | Android x86_64 (`emu-de91`, API 37) | In-place `adb install -r` upgrade from `v0.1.15` APK to HEAD APK | Keep account, downloads, progress, bookmarks, favorites, queue, theme | **PASS**: `QA-ABS` (`srv-1`), Dark theme, `Kids Story One` downloaded + finished + `Clip at 00:12` + favorite + queue + `last_book` all survived without re-login. |
| B-0015 | Android x86_64 (`emu-b279`, API 37) | Interrupted migration (`.tmp` files + `progress.json` + `progress.json.tmp`), 2 restarts | Ignore truncated `.tmp`, fold `progress.json`, preserve `srv-1` keystore entry | **PASS**: `.tmp` artifacts ignored; `progress.json` folded (`7.5s`) and removed; `srv-1` preserved without reassigning legacy `srv-4e6c...` key. |
| B-0015 | Linux x86_64 (`lab.py` headless Wayland) | In-place upgrade of populated `v0.1.15` profile (`Dark`, `QA-ABS`, download, clip, fav, queue) to HEAD | Keep downloaded catalog item, theme, favorites, queue, clip, position, source config | **PASS**: Dark theme, `1 finished · 1 queued`, `Kids Story One` cached download, `Clip at 00:12`, and `QA-ABS` (`srv-1`) survived. Headless screen has no Secret Service daemon, so app surfaced the credential-store warning and `Sign in again` pre-filled with `http://127.0.0.1:25964` / `qa-a`. |
| B-0015 | Linux x86_64 | Interrupted migration (truncated `prefs.json.tmp`, `library_index.json.tmp`, `progress.json.tmp` + valid `progress.json`), 2 restarts | Ignore `.tmp`, fold `progress.json`, keep intact state | **PASS**: `.tmp` files did not corrupt `prefs.json` or `library_index.json`; `progress.json` + `progress.json.tmp` cleared cleanly; source, download, favorite, queue, clip, and Dark theme intact. |
| B-0015 | Linux x86_64 | Rollback: launch `v0.1.15` binary against HEAD-migrated profile | Launch cleanly without crash or data loss | **PASS**: `v0.1.15` loaded Dark theme, `1 finished · 1 in Up Next`, download, clip, and `QA-ABS` (`srv-1`) without errors. (When `v0.1.15` writes `prefs.json`, HEAD-only keys such as `reader_prefs`/`sessions`/`bookmark_sync` are omitted as expected for older schema.) |
| B-0081 | Android x86_64 | Missing endpoint (control) | Fail closed without public network check | **PASS**: Toast `"Debug builds only check updates against an injected test endpoint..."`; no outbound call. |
| B-0081 | Android x86_64 | ABI selection (`arm64-only`, `generic-only`, `arm-x86-uni`, `uni-x86-arm`, `universal-fallback`) | Reject incompatible ABIs; prefer exact `x86_64` over `universal`; fallback to `universal` only when exact absent | **PASS**: `arm64-only` and `generic-only` stopped on `/latest` (`NoCompatibleBuild`, zero APK downloads); both `x86_64`+`universal` orderings fetched `openaudible-x86_64.apk`; `universal-fallback` fetched `openaudible-universal.apk`. |
| B-0081 | Linux x86_64 | Missing endpoint (control) + `android-arm64-only` | Fail closed without endpoint; reject Android-only assets without downloading | **PASS**: Missing endpoint failed closed with toast; `android-arm64-only` fetched only `/latest` (`"v99.0.0 is available but has no build for this device"`) and downloaded 0 bytes. |
| B-0082 | Android x86_64 (`emu-b279`) | Real signed `v99.0.0` x86_64 APK: stage, 503 check, background/force-stop/skip, permission denial + grant, PackageInstaller cancel + confirm | Never launch installer outside explicit `Update` tap; remember Settings denial; survive offline/503; complete install on confirm | **PASS**: Staged real APK; 503 check retained staged `Install`/`Skip`; background, force-stop, and skip produced 0 installer intents; explicit `Update` opened Settings (`permission_required`), Back remembered denial (`"Allow Install unknown apps"`), granting opened `PackageInstaller`, Cancel recovered cleanly, second `Update` -> Install succeeded (`installerPackageName=com.google.android.packageinstaller`, `versionName=99.0.0`). |
| B-0082 | Linux x86_64 | Real `v99.0.0` ELF replacement (`linux-real`): Manual mode close, 503 check while staged, Auto (`idle/close`) close, relaunch | Manual close leaves binary untouched; 503 retains staged update; Auto close replaces binary atomically and cleans cache | **PASS**: `Manual` staged `99.0.0-openaudible-linux-x86_64` and left target ELF sha256 unchanged (`086425e2...`) on close; 503 check kept staged `Install v99.0.0` / `Skip this version`; switching to `Auto (idle/close)` and closing replaced target ELF atomically (`21a44264...`), removed `updates/` cache, and the replaced binary relaunched cleanly. |

## Code Fix Included

- `47edf2a768` (`fix(qa): release state lock before replying in /__qa/requests`) in `scripts/qa-lab-updates.py`: copied JSON payload under `state.lock` before calling `self.reply(...)`, eliminating the re-entrant lock deadlock when `/__qa/requests` logged itself via `done() -> state.add()`. Verified with repeated `GET /__qa/requests`, `POST /__qa/reset`, and live Android/Linux update flows.

## Unit Tests Run

- `setpriv --no-new-privs kache targets lease -- cargo test --lib updater::tests`: **18 passed, 0 failed**
- `setpriv --no-new-privs kache targets lease -- cargo test --lib updater::endpoint::tests`: **3 passed, 0 failed**
- `setpriv --no-new-privs kache targets lease -- cargo test --lib state::storage::tests`: **7 passed, 0 failed**

## Out-of-Scope Observations (Reported Only)

1. In `Profile -> App Updates`, the `Manual` description mentions `"until you tap Update"`, whereas the action button label reads `"Install v<version>"`.
2. In `Profile`, tapping `Check for Updates` when an update check returns an error (e.g., `503` or `NoCompatibleBuild`) causes the `Profile` scroll position to jump back to the top.
3. On Android, `App Updates` renders the `Manual` / `Auto (idle/close)` toggle label even though `InstallMode::current` resolves to `ExplicitOnly` (`close_install_supported() == false`).
