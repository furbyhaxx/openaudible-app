---
document:
  type: "plan"
  id: "PLAN-0001"
  title: "OpenAudible audit repair and verification"
  description: "Work order, evidence, expected behavior and Linux, Android and web checks for the complete 0.1.15 audit."
  status: "published"
  revision: 3
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T17:28:02+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  changelog:
    - revision: 3
      reason: "Record the first isolated checks without closing incomplete rows."
      changes: ["Linked Linux, Android and web evidence and recorded device gaps."]
---

# OpenAudible · audit repair and verification

**PLAN-0001 · baseline 0.1.15, commit `41c0f5054fe084f31e43b4c0d69bdea7bb5c497c`.**
The release must build on Linux, Android and the web. Preserve accounts, saved work and playback across failure, restart and device changes. Make controls tell the truth about what the current device can do.

## Progress and order

- **Done:** isolated ABS 2.38.0 lab, Hobel pin update, wasm compilation, initial [platform checks](evidence/checks.md). No row has passed its full matrix yet.
- **Now:** combine playback, storage, discovery and server changes. Recheck native and browser login, authenticated streaming and cold offline resume on the combined build.
- **Next:** exercise upgrade, revocation and cross-device conflicts. Physical audio, keyguard, Bluetooth and assistive technology checks need suitable devices.
- **Then:** run 04–11 by prerequisites below. Bring forward independent P1 work, especially Android installer consent and hit testing after 00. Start list migrations after 01–02 and lock-screen changes after 03. Integrate 12 by capability, without holding correctness fixes for unrelated new products.

Stage numbers group work, not mandatory serial releases. P1 = broken flow, privacy, data or release risk, P2 = incorrect or missing normal behavior, P3 = polish or optional expansion. Each row is one completion unit; its linked evidence, detailed steps and platform controls are part of this plan. Split risky changes into tested commits without closing the row early. If multiple rows touch one state owner, serialize integration there. Otherwise use isolated worktrees and separate test profiles.

## Evidence key

The table maps 221 numbered observations: S01–S42 state, P01–P49 playback, UI-01–UI-51 views, OA-01–OA-32 comparison, D-01–D-24 Linux and A1–A23 Android. One row may resolve several reports of the same behavior. WEB records the compiler failure, DEP the owned revision check. SHARE, ADMIN and WEB-OFFLINE preserve table gaps. EXTEND, TRACK and CAST split the bundled player comparison into explicit outcomes.

- Source reviews are hypotheses about runtime effects. Force the stated ordering, inputs or boundaries first. If disproved, save the counterexample and a regression check instead of changing correct behavior. For feature comparisons, verify the server version and permissions before coding. The [ABS API reference](https://api.audiobookshelf.org/) is not a substitute for a live contract test.
- The prior Linux run used 390×844 and 1280×800, a real 54-title catalog and a demo clock. No audio sink, portal or Secret Service was available. 39 + 21 native tests and `hobel audit .` passed, despite the real focus and pointer failures. Never count the optional live test without proof of a network request.
- The Android run used a debug API 37 x86_64 emulator at 1080×2400, 420 dpi. Six local matches plus 54 server titles yielded 54 merged rows. Sleep expiry, notification controls, offline play and restart, reconnect upload, deep links and shortcuts worked on tested paths. An asleep emulator and synthetic noisy broadcast are **not** secure lock-screen or Bluetooth proof. Mid-transfer resume after a network drop, the installer, actual audio routing, tablet and Wear were not checked; Wear is not a declared app target. No browser runtime result exists at baseline: two E0599 errors blocked compilation.
- Linked WebP files in `evidence/` are compact copies of selected prior frames. Other screenshot and log names refer to the original runs at `devsrv01:/mnt/cache/user/furbyhaxx/oa-audit/DesktopLiveQA/` or `devsrv01:/mnt/cache/user/furbyhaxx/oa-audit/AndroidLiveQA/`. Treat those originals as temporary. The observations and reproduction checks in each item stand without them. Never commit raw credentials, environment dumps, user audio or session URLs.
- Hobel citations refer to [the dependency](https://git.viitrium.io/nukular/hobel) at `1a81f6e7e775`, under `crates/hobel-media/src/video/player.rs`, `crates/hobel-media/src/session/machine.rs` and `crates/hobel/android/src/main/java/dev/hobel/HobelMediaService.kt`. Retest before attributing a defect to the framework. Fix framework-owned behavior upstream, then adopt and test the pin separately.

## Provisioning before acceptance

Start these checks during 00. A missing facility blocks that evidence row and its dependent exit, not unrelated work. Do not install software or change device security on a shared host to bypass a missing prerequisite.

- **Linux:** devsrv01 can cover headless input, layout, missing-service errors and builds. Reserve an authorized desktop with working audio, Secret Service, a file portal and screen reader for the positive cases. Confirm those services with actual playback, credential readback after restart, folder selection and spoken navigation. Record the host and output device. Until available, mark those results blocked; a demo clock or silent sink does not count.
- **Android:** reserve a dedicated test-signed arm64 handset with an existing secure lock, wired and Bluetooth outputs at the start. Use a disposable emulator for the scripted noisy event. The script requires an emulator serial and privileged broadcast, so never run it on the phone. Manually lock the handset, wake to the still-locked keyguard, record the visible media title and position, operate pause, seek and resume, wait through a track transition, then disconnect each route separately. Compare output and position after unlock; never capture an unlock secret. Record physical-device rows as blocked until the equipment is assigned.
- **Isolated test harness to implement in 00:** add `scripts/qa-lab.sh` with `up`, `web`, `updates` and `down` operations. Run them from the checkout. Use `OPENAUDIBLE_TEST_SERVER_LIBRARY` for the ABS name and `OPENAUDIBLE_TEST_LIBRARY` for the local path. Use per-run leased loopback ports and a unique directory under `/mnt/cache/user/$USER/`. Pin a tested ABS image digest, mount only generated writable fixtures plus fresh config and metadata, wait for `/status`, seed the accounts below and verify expected IDs and item counts. Generate labelled tones with FFmpeg, including a 10-second single-track book, two distinguishable short tracks, chaptered audio with art and longer credits fixtures. Keep credentials in a private session environment; print only non-secret endpoints. `down` must remove only that run’s container, proxy, test data and leases, including after failure.
- **Browser:** implement `bash scripts/qa-lab.sh web <bundle-dir>` to serve the release output with correct wasm MIME type on a leased secure loopback origin. Serve the UI and its assets locally and proxy ABS routes including login, authorization, media ranges and event upgrades to that run’s container. Preserve query and range semantics without logging secrets. Check `window.isSecureContext`, real login, a cover and a seek against the same origin before taking browser evidence. Use the same frontend port for restart tests.
- **Updates:** implement `bash scripts/qa-lab.sh updates <fixture-dir>` to serve private version listings, hashes, good and bad test packages. Use `OPENAUDIBLE_UPDATE_API_URL` on isolated Linux copies. The runtime environment lookup at `src/updater.rs:371-391` is insufficient for installed Android apps. Add a test-build-only endpoint injection and verify the resolved origin before any request. Fail closed if missing. Confirm the distribution artifact contains no fixture endpoint and perform no live installation against public releases.

## Prepare the test data

1. Use isolated native data, config, cache and test keyring, a clean Android app profile and a fresh browser origin. Preserve an untouched 0.1.15 profile and a separate upgrade copy. Record commit, ABI, browser, ABS version, permissions and logical and physical sizes. Do not use production accounts. Run destructive, permission and migration cases only on disposable copies.
2. Use `bash scripts/qa-lab.sh up` once implemented. Keep `abs-openaudible-dev` and its read-only media on port 13378 untouched; `scripts/dev-library.sh:46-75` assumes the first library and is not the isolation harness. Export `OPENAUDIBLE_TEST_SERVER`, `OPENAUDIBLE_TEST_USERNAME` and `OPENAUDIBLE_TEST_PASSWORD` for the disposable run. The emulator reaches its loopback service via `10.0.2.2:<leased-port>`. Use a private approved connection for hardware. Decouple selection in `tests/app_tests.rs:851,1011-1014` and `src/state_downloads.rs:458` from the development name and first result. Until then provide a matching first library with a short playable title and a chaptered title with art. Run the shuffled-order case separately.
3. Prepare accounts A and B with overlapping IDs, two book libraries including Kids Audiobooks in swapped order, one revoked source and a read-only account. Use a second client to inspect server state. Seed a unique server title, six local twins, an unrelated near-match, no-chapter media, a multi-chapter cache, two short distinguishable tracks, and a book ending in credits. Keep a manifest of expected lengths, chapter and track offsets, sizes and content hashes.
4. Add fixtures under the existing test patterns (`tests/app_tests.rs:674-724`, `src/local/tests.rs`, `src/state_downloads.rs:433-446`). For deterministic failure cases control the clock and hold responses at the transport boundary. Exercise reversed completions, 401, timeout, 503, malformed data, range errors, quota and storage failures. Repeat the user-visible path with the real server after the focused test. Never send test corruption to a shared server.
5. Before migrations, snapshot the disposable profile, including queued positions, marks with adjacent timestamps, colliding lists, pins and pending jobs. Record counts and identities without secret values. Interrupt after staging and before replacement. Restart twice. On failure keep the original readable and restore the copy; never silently reassign data to an account or overwrite the only credential.

## How to run every row

Run the row’s test and its item-specific assertions on each named target. **All** means Linux, Android and web. **Native** means Linux and Android plus the web control in the item. **Android** and **Web** include the two other targets as controls. Where a fixture depends on SAF, a keyring or another OS service, test it on its owning platform and use the equivalent path or verify its absence elsewhere. A capability guard is a test, not proof of an unavailable implementation. Repeat earlier guards when a later item introduces that capability.

| Target | Real surface and variants | Required proof |
|---|---|---|
| Linux | Run the leased binary on a private display. Start at 1280×800 and 1920×1080, resize through 900×700, 700×600, 390×844 and 320 wide. Repeat with real audio, keyring and portal, then with each unavailable. | Mouse at painted centers and edges, keyboard-only, desktop screen reader, file picker, real output and stderr. No demo-only playback verdict. |
| Android | Debug x86_64 API 37 phone and adaptive tablet, portrait and landscape, then release-equivalent arm64 phone with actual lock, focus interruption, wired and Bluetooth devices. | Tap, hardware keyboard, Back and predictive Back, TalkBack, rotation, force-stop and restart, media session plus actual audio, notification and lock screen, metered handover, logcat. |
| Web | Serve a production bundle and ABS on one secure origin. Drive Chrome via Playwright at 320 wide, 390×844 and 1280×800; exercise touch and keyboard, fresh tab, reload and storage denial. | Inspect rendered canvas and accessibility tree, focus, errors, failed requests and sanitized media ranges. Test background/restore, offline, clean origin and denied permissions. |

Per item, execute the stated scenario and an inverse case on each primary platform. On the other targets execute the specified controls. Start at Linux 1280×800, Android phone portrait and web 390×844, English and default theme. Add every variant named in that item, its failing baseline size and its opposite state. For a layout change include narrow and wide, both themes, rotation on adaptive mobile and large text. A render-only change still needs interaction. Run the broader matrix below in 09 and again on the integrated candidate, covering all combinations relevant to the changed surfaces; reuse a capture only for the same build, state and size.

For UI rows exercise empty, loading, error, long content and normal states as applicable. Cross English and German with light and dark, mixed system/app themes, high contrast and reduced transparency. Compare 1.0×, 1.3× and 2.0× mobile text and browser zoom. Capture before/after images and accessible bounds. Open each frame and check clipping, target alignment, contrast and focus. Use `ui-ux-testing` and the matching `gui-testing`, `android-testing` or `browser-testing` instructions. Lease displays, ports and emulators; reset test settings and release only resources started by this run.

Commands from the repository root on devsrv01. Use the relevant focused tests while iterating. The live test must actually contact ABS; check the password is present without printing it. Run the full native gate once on the integrated candidate. Do not pipe away exit statuses.

```sh
just check-artifacts
bash scripts/owned-deps.sh
hobel check --pins-only
kache targets lease -- cargo check --target wasm32-unknown-unknown --lib
kache targets lease -- hobel build web --release
kache targets lease -- cargo build
kache targets lease -- cargo run -- --scene now-playing
kache targets lease -- cargo run
kache targets lease -- hobel build apk --debug --abi x86_64
# Release candidate, using the project signing setup:
kache targets lease -- hobel build apk --release --abi arm64-v8a
# Install the built APK on the leased emulator, select it with ANDROID_SERIAL,
# open a real track for the first run, then a <15 s book and empty queue for the second.
bash tests/android_playback.sh
bash tests/android_playback.sh --track-end
(
set -e
# Require non-empty exported values, not shell-local variables.
for key in OPENAUDIBLE_TEST_SERVER OPENAUDIBLE_TEST_USERNAME OPENAUDIBLE_TEST_PASSWORD; do
    test -n "$(printenv "$key")" || exit 1
done
HOBEL_PAINT_KEEP_STRICT=1 kache targets lease -- cargo test --test app_tests live_audiobookshelf_catalog_and_stream -- --exact --nocapture
HOBEL_PAINT_KEEP_STRICT=1 kache targets lease -- cargo test --lib state::download_manager::live_tests::a_downloaded_book_resumes_and_plays_offline -- --exact --nocapture
HOBEL_PAINT_KEEP_STRICT=1 kache targets lease -- cargo test --test app_tests multisource_merge_filter_local_multitrack_playback_and_server_merge -- --exact --nocapture
HOBEL_PAINT_KEEP_STRICT=1 kache targets lease -- cargo test
kache targets lease -- hobel audit .
)
```

Require exactly one executed test per focused command and no skip message. In the isolated harness require server-side proof: the test account’s new playback session for the catalog test, a resumed range response for the download test, and the matching remote library read for the merge test. Add a required-live test mode in 00 which fails on missing configuration instead of returning success. Keep the ordinary offline test suite independent. `src/state_downloads.rs:467` currently fetches detail before playback, so that test alone cannot detect the cold sparse-catalog bug. Add the detail-free case.

Close interactive runs before launching the next one. On the release candidate also build the normal arm64 package, verify the actual merged manifest and rerun cold launch, playback, update and permission paths. Use a private update fixture and disposable installations. Never replace the development executable, publish a release, or install an update on a user device as part of this plan.

<a id="stage-00"></a>

## 00 · Build and immediate playback blockers

Entry: reproduce on the recorded revision with the dependency check and direct wasm command above. Capture the exit code. Keep the package update separate so it cannot conceal the original result.

1. Compare the checked-out Hobel history, changelog and examples again. At audit planning time only the release commit intervened. Apply all pins together and prove no second revision remains. If history has diverged, stop the update for review and keep working on the recorded baseline.
2. At `src/downloads.rs:237` and `src/state_downloads.rs:88-147,248` align conditional compilation with UI capabilities. Compile the library and bundle, then exercise actual sign-in, cover, play, seek and sign-out. Do not introduce a fake successful disk method. Keep credentials out of traces even while reproducing the old code.
3. In `src/api.rs:247-289` retain expanded chapter metadata and in `src/state_downloads.rs:360-395` merge the current progress without replacing good chapter data with empty catalog fields. Cover fresh and legacy manifests. Run the existing offline test plus cold launch without a prior detail fetch. Record chapter count, first and last jump, media title and exact timer endpoint.

Exit: all three targets can play a server item; verified media URLs contain no account token, cached audio preserves chapter controls, native operations still work and unavailable browser actions are absent.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0001](../../backlog/B-0001-bring-all-hobel-pins-forward-together.md) · P2 | Bring all Hobel pins forward together | DEP | All | Run the pin check and the focused library and UI tests. Compare all three builds against the audit baseline; record the separate web failure until repaired. No mixed Hobel revisions. |
| [B-0002](../../backlog/B-0002-restore-the-web-build-and-gate-native-actions.md) · P1 | Restore the web build and gate native actions | P01, WEB, UI-24 | Web | Check wasm directly, bundle and open it. Visit Welcome, Ready, Profile and a book. No unavailable folder, update or download action is offered. Native storage and update actions remain reachable. |
| [B-0003](../../backlog/B-0003-keep-account-tokens-out-of-media-urls.md) · P1 | Keep account tokens out of media URLs | OA-08 | Web | With a disposable login load art, play, jump across tracks and sign out. Inspect browser requests and sanitized proxy output: no account token in URLs, redirects or copied links. An expired session must stop protected fetches. |
| [B-0004](../../backlog/B-0004-keep-chapters-on-cold-downloaded-and-cached-playback.md) · P1 | Keep chapters on cold downloaded and cached playback | P26, A1 | Native | Download before visiting detail, then restart offline. Play via row, queue and Android shortcut. Compare every chapter and jump with streaming, including chapter sleep. Repeat with a warmed cache and a genuinely chapterless book. |

<a id="stage-01"></a>

## 01 · Accounts, onboarding and catalog lifecycle

Entry: buildable targets and disposable upgrade profiles. Implement in the following dependency order, with the two cancellation paths sharing the same lifetime rules.

1. Trace `src/sources.rs:183-190,283-291` into `src/state_sources.rs:229-279,695-756`, storage and download restoration. Define stable account, library, item and source keys. Map legacy references only with evidence of the owner. Quarantine ambiguous artifacts and expose recovery. Commit the migration before switching consumers.
2. Tie asynchronous catalog, picker, playback and credential completions to a source incarnation or wizard attempt. Delay each independently. Remove or cancel during the delay, then submit a second valid request. Assert the latest state again after restart. Serialize keyring writes per source.
3. In `src/views/settings.rs:295-522` separate pause, sign-out, reconnect and confirmed deletion. Show what happens to offline media and pending saves. In `src/state_sources.rs:779-799` replace selection by name with the library picker, support missing choices and retain identities when reconnecting. Verify storage with a second account, including the same server URL.
4. Exercise a cancelled and successful demo exit, delayed folder add, partial offline startup and refresh with mixed response times. Verify the last successful catalog remains usable. Run `multisource_merge_filter_local_multitrack_playback_and_server_merge` plus updated onboarding tests and the two-account live matrix.

Exit: only the selected library and account can read, play or upload their data. Recovery never requires deleting pending work. No stale operation survives a cancelled wizard, and no sample state enters real preferences.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0005](../../backlog/B-0005-reject-late-work-from-removed-or-paused-sources.md) · P1 | Reject late work from removed or paused sources | S01, S27 | All | Delay each reply, remove A and configure B, then release A last. Neither A’s rows, session, keyring entry nor audio may return. B still works after restart. |
| [B-0006](../../backlog/B-0006-isolate-accounts-and-their-retained-files.md) · P1 | Isolate accounts and their retained files | S02, P06, OA-28 | All | Use two accounts with the same item ID. Download on A, remove it and add B. Restart offline and inspect B’s library, disk use, shortcuts and pending writes. No cross-account data or unmanaged pins; unrelated files remain intact. |
| [B-0007](../../backlog/B-0007-separate-sign-out-from-permanent-source-removal.md) · P1 | Separate sign-out from permanent source removal | UI-07, D-03 | All | Queue a position offline. Cancel removal and restart; it must remain. Sign out and back in as the same account and verify one upload. Explicitly confirm removal on another fixture and verify only that source disappears. |
| [B-0008](../../backlog/B-0008-reconnect-an-existing-account-without-starting-over.md) · P1 | Reconnect an existing account without starting over | S04, UI-23, OA-15 | All | Expire authorization during an offline save. Try a wrong password then reconnect. Exactly one source remains, previous references resolve and only its outstanding work retries. Include browser reload and missing keyring. |
| [B-0009](../../backlog/B-0009-protect-credentials-during-migration-and-keyring-failures.md) · P1 | Protect credentials during migration and keyring failures | S36, D-20 | Native | Fault the write, restart, recover the old login and retry migration. Race save with removal. Successful migration retains exactly the intended credential. On a host without Secret Service the warning survives navigation. |
| [B-0010](../../backlog/B-0010-cancel-pending-onboarding-when-leaving-the-wizard.md) · P1 | Cancel pending onboarding when leaving the wizard | S11, UI-03 | All | Pause login or folder enumeration, go Back, start a different source, then finish the first request. Only the second may change Ready, credentials, navigation or storage. |
| [B-0011](../../backlog/B-0011-choose-libraries-explicitly-and-preserve-the-selection.md) · P1 | Choose libraries explicitly and preserve the selection | S19, UI-08, OA-01, OA-02 | All | Offer two book libraries including Kids Audiobooks in both orders. Select the other, restart, add the second, revoke one and refresh. Verify its records remain isolated, no silent substitution, and clear zero/one-library states. |
| [B-0012](../../backlog/B-0012-make-demo-entry-and-exit-reversible.md) · P1 | Make demo entry and exit reversible | S20, UI-02, D-11, D-23, D-24 | All | Start demo playback, cancel an add, then add a real folder or server. Check player, lists, favourites, history and stats after restart. Try Leave demo separately. No seeded values leak or real records disappear. |
| [B-0013](../../backlog/B-0013-finish-refresh-exactly-once-for-all-eligible-sources.md) · P2 | Finish refresh exactly once for all eligible sources | S18, UI-22, UI-21 | All | Mix slow and fast servers, local-only, no credentials, paused and failed sources. The spinner lasts through the last result, always stops and never silently discards a paused index. |
| [B-0014](../../backlog/B-0014-explain-partial-catalogs-and-refresh-on-reconnect.md) · P2 | Explain partial catalogs and refresh on reconnect | UI-20, A7, UI-50 | All | Start offline with a partial catalog, open Home and Library, reconnect without pulling. Counts return to the online baseline once, including the 8 versus 54 audit case where available. Test long errors and an empty account. |
| [B-0015](../../backlog/B-0015-define-app-and-storage-identity-across-upgrades.md) · P2 | Define app and storage identity across upgrades | OA-24 | All | Upgrade a populated 0.1.15 profile. Verify sources, credentials, index, cached audio and settings remain reachable on native platforms; browser storage stays origin-scoped. Test rollback on a copy. |

<a id="stage-02"></a>

## 02 · Progress and cross-device reconciliation

After 01. Use one per-item record for visible state with distinct local cursor, pending mutation and server acknowledgment. Update source, detail and transport together. Extend the restart, sync-off and conflict tests in `src/state_progress.rs:527-602`. Drive both directions between each pair of platforms. Exit only when a third read after reconnect and cold start still shows the selected position and finish mark.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0016](../../backlog/B-0016-make-finished-marks-and-position-survive-rebuilds.md) · P1 | Make finished marks and position survive rebuilds | S05, S06, UI-25 | All | Mark a loaded book unfinished at 99%, pause, switch sources, rescan and restart. All surfaces agree and the next tick cannot undo it. Mark finished mid-book, replay, and repeat with sync disabled. |
| [B-0017](../../backlog/B-0017-resolve-local-and-server-twins-through-one-identity.md) · P1 | Resolve local and server twins through one identity | S07, P14, S25, P29 | Native | Save server references first, add the matching local book, play locally and change position remotely. Resolve the conflict, toggle each source and restart. One row, valid links and the selected server position must survive. |
| [B-0018](../../backlog/B-0018-make-continue-and-stay-apply-exactly-what-they-show.md) · P1 | Make Continue and Stay apply exactly what they show | S08, S15, S16 | All | Return an older catalog after each choice. Test equal times with opposite marks, an explicit chapter request and a merged book. Compare displayed choice, actual clock, restart and server readback. |
| [B-0019](../../backlog/B-0019-preserve-unsent-completion-through-replay.md) · P1 | Preserve unsent completion through replay | S17 | All | Finish offline, replay to 30 s, restart and reconnect. Server retains completion, replay resumes at 30 s and an old acknowledgment cannot clear a newer intent. Disable sync and verify no pending write escapes. |
| [B-0020](../../backlog/B-0020-retry-failed-sync-without-blocking-playback-indefinitely.md) · P2 | Retry failed sync without blocking playback indefinitely | S12, S13 | All | Inject timeout, malformed JSON, 401 and 503 in turn. Restore the same Wi-Fi connection without a network event. Verify recovery, sign-in prompt where appropriate, no busy loop and one accepted final save. |
| [B-0021](../../backlog/B-0021-keep-one-book-s-conflict-from-blocking-another.md) · P2 | Keep one book’s conflict from blocking another | S14 | All | Queue two books, open onboarding and force a conflict on A. Play B, dismiss A, then reopen. B must play and sync independently; unresolved A remains recoverable. |
| [B-0022](../../backlog/B-0022-avoid-rewriting-the-whole-index-on-backgrounding.md) · P2 | Avoid rewriting the whole index on backgrounding | S35 | All | Compare a large unchanged library before and after ten background transitions. Measure write count and latency, verify no full-index writes for progress alone and restore the final seek after forced exit. |
| [B-0023](../../backlog/B-0023-separate-reset-hide-and-unfinished-actions.md) · P2 | Separate reset, hide and unfinished actions | OA-22 | All | Hide a partially played book and restore it, then reset it offline and reconnect. Verify Continue, Library, clips, server state and the sync-off variant independently. |

<a id="stage-03"></a>

## 03 · Playback intent and track transitions

After the identity and conflict rules in 01–02. Make the newest user request authoritative before any await, then fence callbacks and activate audio before queue commit. Exercise local, streamed and downloaded tracks interchangeably. Extend the queue and timer scenarios in `tests/app_tests.rs:303-511`. Exit with one transport, one queue decision and no audio after an expired automatic transition.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0024](../../backlog/B-0024-honor-the-most-recent-playback-request.md) · P1 | Honor the most recent playback request | S09, P17 | All | Hold A at each async boundary. Start downloaded B, resume C or cancel, then release A. Only the latest intent owns audio, mini-player, clock and notification. |
| [B-0025](../../backlog/B-0025-consume-queue-entries-only-after-playback-starts.md) · P1 | Consume queue entries only after playback starts | S24, P28, UI-09 | All | Try manual and automatic advance with a disabled source, offline failure, conflict dismissal and late media error. Restart and retry: the item remains until it plays and the next item stays ordered. |
| [B-0026](../../backlog/B-0026-recover-from-missing-local-or-corrupt-downloaded-audio.md) · P1 | Recover from missing local or corrupt downloaded audio | S26, P13, P27 | Native | Remove a local file after selection. Try a complete download without credentials, a corrupt copy while online and all copies unavailable offline. Keep position; no repeated open loop or false playing state. |
| [B-0027](../../backlog/B-0027-distinguish-android-documents-across-roots-and-revisions.md) · P1 | Distinguish Android documents across roots and revisions | P02, P46 | Native | On Android select two roots with different audio at Book/01.mp3. Alternate, replace one in place, deny access and fail the rename. Check audible identity and recovery. On Linux use two distinct paths as control. |
| [B-0028](../../backlog/B-0028-switch-files-without-blocking-controls-or-lying-about-playback.md) · P1 | Switch files without blocking controls or lying about playback | P03, P16 | Native | Use a slow provider, seek across files and press Pause during copy. Fail the next file at natural end and retry. Controls respond, audio never restarts after cancellation and a failed transition reports paused once. |
| [B-0029](../../backlog/B-0029-handle-unknown-durations-and-fractional-chapter-boundaries.md) · P1 | Handle unknown durations and fractional chapter boundaries | P15, P45 | All | Play two unknown-length tracks followed by a known one, then a chapter shorter than one second. Verify order, exact seek bounds, one completion and queue advance. Include an all-unknown book. |
| [B-0030](../../backlog/B-0030-resume-a-partial-replay-consistently.md) · P2 | Resume a partial replay consistently | S28, P30 | Native | Replay a finished title, switch away mid-track and return before and after restart. Match the streamed cursor and retained finish flag; explicit chapter selection still wins. |
| [B-0031](../../backlog/B-0031-stop-queued-playback-at-an-expired-timer.md) · P1 | Stop queued playback at an expired timer | P43 | All | Delay the next book across expiry, then repeat just before expiry and with a user-initiated Play. Only automatic starts after expiry are suppressed. Check with screen asleep on Android. |

<a id="stage-04"></a>

## 04 · Download integrity and storage

After 01 and 03. Fix manifest identity and publication before retries, cache accounting and status UI. Use a private HTTP fixture with byte-range control. Compare on-disk bytes, hashes and storage reporting after each interruption. Exit when corrupt data cannot become complete, pins remain protected and budget and network policy hold across restarts.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0032](../../backlog/B-0032-enforce-the-listening-cache-budget-and-recover-orphan-files.md) · P1 | Enforce the listening-cache budget and recover orphan files | P07, P08, P25 | Native | Cross 1 GB in one book, interrupt its first fetch, restart, touch an older track and unpin a large download. Compare actual unpinned bytes to usage and eviction order. Clear without deleting pins or interrupting playback. |
| [B-0033](../../backlog/B-0033-reject-stale-manifests-before-opening-cached-tracks.md) · P1 | Reject stale manifests before opening cached tracks | P09 | Native | Change the server list from one to three tracks, reorder, replace and shrink it. Complete an old job last. Only current bytes may play; no crash or mismatched manifest. |
| [B-0034](../../backlog/B-0034-cancel-every-phase-of-a-download-safely.md) · P1 | Cancel every phase of a download safely | P10, UI-04, P22 | Native | Cancel while fetching metadata and again mid-transfer. Re-add immediately and deliver stale completions out of order. Restart: no resurrected job, missing new files or leftover temporary manifests. |
| [B-0035](../../backlog/B-0035-recover-interrupted-and-promoted-transfers.md) · P1 | Recover interrupted and promoted transfers | P11, P21, P23 | Native | Drop a connection without changing network type, pin a running stream, return 404 while paused, then recover. Verify bounded request count, retry after restart and complete offline playback. |
| [B-0036](../../backlog/B-0036-verify-resumed-downloads-byte-for-byte.md) · P1 | Verify resumed downloads byte for byte | P12 | Native | Interrupt a known fixture. Serve valid and wrong-offset 206, truncated data, changed validator, 200 and 416. Compare the final bytes with the original complete object; no incomplete track is marked playable. |
| [B-0037](../../backlog/B-0037-show-actual-transfer-status-and-explicit-cancellation.md) · P2 | Show actual transfer status and explicit cancellation | P18, P19, A6, UI-33 | Native | Begin on cellular with mobile downloads off. Verify Waiting with no payload, resume on Wi-Fi, then exercise unknown and changed lengths. Percent stays within 0–100 and only a verified file shows complete. Cancel explicitly. |
| [B-0038](../../backlog/B-0038-apply-network-policy-during-transfers.md) · P2 | Apply network policy during transfers | P20, D-15 | Native | Switch Wi-Fi to cellular mid-file and revoke permission during transfer. Bytes stop until eligible and resume once. Check desktop with and without metering support; no meaningless switch. |
| [B-0039](../../backlog/B-0039-recreate-a-cleared-streaming-window.md) · P2 | Recreate a cleared streaming window | P24 | Native | Stream track 2, switch to a local title, clear and return to track 2. The current and next tracks are cached again once. Repeat after eviction. |
| [B-0040](../../backlog/B-0040-manage-downloads-separately-from-temporary-cache.md) · P2 | Manage downloads separately from temporary cache | UI-34, D-09, A10, OA-17 | Native | Pin two titles, stream another, go offline and find both in grid and list. Clear cache, remove one, cancel bulk delete then confirm. Verify files, totals, remaining playback and restart on both native platforms. |

<a id="stage-05"></a>

## 05 · Background audio and system integration

After 03; repeat handoffs after 04. Compare player clock, media session, audible output and ABS progress before and after every transition. Verify physical routes and focus independently of synthetic events. Exit only when locked playback still obeys skips, pause, timers, queue, interruption and idle-save rules. Keep the previously working deep-link path covered.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0041](../../backlog/B-0041-use-a-live-media-clock-for-skips-and-metadata-changes.md) · P1 | Use a live media clock for skips and metadata changes | P04, P39 | Native | Let the screen sleep for a minute without frame ticks. Skip both ways, cross a chapter and complete cache adoption. Compare actual audio time with the session clock within one second; no rewind. |
| [B-0042](../../backlog/B-0042-checkpoint-background-listening-without-a-timer.md) · P1 | Checkpoint background listening without a timer | P05 | Native | Play with the screen off and no timer for several save intervals. Verify server checkpoints and local recovery after process death. Pause for another interval: no inflated listening time or busy polling. |
| [B-0043](../../backlog/B-0043-respect-denied-focus-interruption-and-ducking.md) · P1 | Respect denied focus, interruption and ducking | P40, P41, P42 | Android | Deny focus, interrupt then regain it, duck across a track switch and disconnect headphones during interruption. Verify audio output and session state; never resume after manual pause or unplug. |
| [B-0044](../../backlog/B-0044-identify-the-book-in-media-controls-and-restore-artwork.md) · P2 | Identify the book in media controls and restore artwork | P38, A3, A9 | Native | Compare the same item streamed, local and cached after restart, then rapidly switch books. Inspect Android shade, secure lock screen and supported desktop media controls. Title remains identifiable and artwork belongs to the active item. |
| [B-0045](../../backlog/B-0045-extend-android-playback-checks-beyond-pause-and-replay.md) · P2 | Extend Android playback checks beyond pause and replay | P49 | Android | Verify two different tracks advance asleep, final stop and replay, noisy event, manual pause versus focus regain and both skip directions. Check media and output state together. Repeat on hardware with Bluetooth and wired audio. |
| [B-0046](../../backlog/B-0046-guard-packaged-deep-links-and-coalesce-launcher-updates.md) · P3 | Guard packaged deep links and coalesce launcher updates | A22, OA-23 | Android | Launch from a shortcut, warm and cold links and an invalid ID. Inspect merged intent filters, target book and logs. Rapid publishes end with the latest three eligible links or fewer; real failures remain visible. |
| [B-0047](../../backlog/B-0047-disambiguate-active-and-default-audio-outputs.md) · P3 | Disambiguate active and default audio outputs | A13, UI-49 | Native | Use two same-name endpoints. Route away from the default and back, then disconnect. Verify actual output, one active selection, a distinct default marker and accessible names. |

<a id="stage-06"></a>

## 06 · Local ingestion and metadata

After 01 and 03. Use the same directory contents through Linux paths and Android SAF. Compare quick load, on-demand probe, full scan and restart against one known timeline. Require stable membership, chapter offsets, artwork and saved positions. On web exercise equivalent remote items and negative folder controls.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0048](../../backlog/B-0048-invalidate-metadata-and-cover-caches-on-change.md) · P2 | Invalidate metadata and cover caches on change | P31, P32, S34 | Native | Modify only metadata.json, audiobook.nfo, author.nfo and series.nfo in separate scans. Replace art under an unchanged name; fail and recover a cover request. Verify list, detail and restart without touching audio. Repeat the remote-art case on web. |
| [B-0049](../../backlog/B-0049-keep-quick-and-full-scan-timelines-and-credits-consistent.md) · P2 | Keep quick and full scan timelines and credits consistent | P33, P34, P35 | Native | Open a two-disc book mid-scan with tracks 2 and 10, embedded M4B chapters and conflicting filenames. Compare titles, subtitles, language, deduplication and chapter jumps before and after a full scan and restart. |
| [B-0050](../../backlog/B-0050-distinguish-invalid-audio-from-temporary-probe-failures.md) · P2 | Distinguish invalid audio from temporary probe failures | P36, P47 | Native | Test a metadata-only ASF, a valid track and a transient short read or permission failure. Restore access without editing the file. Only verified non-audio stays hidden. |
| [B-0051](../../backlog/B-0051-remap-playback-and-bookmarks-when-a-scan-drops-tracks.md) · P2 | Remap playback and bookmarks when a scan drops tracks | P37 | Native | Save marks before, inside and after a bad middle track. Remove it, rescan twice and restart. Surviving marks and playhead address the same content, missing content is explained and offsets never shift twice. |
| [B-0052](../../backlog/B-0052-make-folder-selection-failures-and-long-paths-understandable.md) · P2 | Make folder selection failures and long paths understandable | D-10, A23 | Native | On Linux try with and without a portal, enter a path manually and scan. On Android pick a long URI and revoke permission. Check readable selection, accessible full path, recovery and no silent button. |

<a id="stage-07"></a>

## 07 · Clips, lists and queue membership

After 01–02, with 03 for queue consumption. Repair identity and startup hydration before adding remote writes. Use a private profile with old collisions, near-equal clip times and a merged twin. Compare persisted and visible memberships after every restart. Exit when all edits affect only the chosen record and retries are idempotent.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0053](../../backlog/B-0053-restore-saved-and-legacy-clips-before-the-first-write.md) · P1 | Restore saved and legacy clips before the first write | S03, S40 | All | Start with local, imported and legacy marks on a server-only profile. Refresh immediately, restart twice, then sign in as another account. No lost, duplicated or cross-account notes. |
| [B-0054](../../backlog/B-0054-edit-and-delete-the-exact-clip-selected.md) · P1 | Edit and delete the exact clip selected | UI-05, UI-06, D-19, OA-18 | All | Save two clips in one second and two straddling a second boundary. Advance playback, edit the first note and delete a neighbor. Check exact times, notes and counts after restart from detail, swipe, car mode and player. |
| [B-0055](../../backlog/B-0055-synchronize-audiobookshelf-bookmarks-in-both-directions.md) · P1 | Synchronize Audiobookshelf bookmarks in both directions | OA-03, S38, OA-26 | All | Use two clients. Create offline, edit online, delete on each side and reconcile in both orders. No reappearing deletions, duplicate retries, loss of private text or uploads when disabled. Verify the server record independently. |
| [B-0056](../../backlog/B-0056-prevent-custom-list-identity-collisions.md) · P1 | Prevent custom-list identity collisions | S21, UI-01 | All | Create A and B, delete A, create C. Rename B, add different titles to each, restart and delete C. B survives. Repeat with a previously colliding saved pair. |
| [B-0057](../../backlog/B-0057-complete-list-creation-removal-and-favourite-persistence.md) · P2 | Complete list creation, removal and favourite persistence | S22, UI-11, S37, UI-12, S23, UI-13 | All | Select three books, create a list and open it. Remove one, undo, then remove two. Bulk-favourite and restart immediately. Check exact membership, no duplicates, and cancel creates nothing. |
| [B-0058](../../backlog/B-0058-keep-queue-order-and-collection-counts-meaningful.md) · P2 | Keep queue order and collection counts meaningful | S39, UI-14, UI-35, OA-29 | All | Queue a sorted selection twice across restarts. Pause one source, open each collection, compare counts and visible or unavailable rows, then re-enable. No phantom empty collections or silent reordering. |

<a id="stage-08"></a>

## 08 · Player and navigation layout

May start after 00 with demo scenes; require 03–05 for real playback proof. Compare input routing, paint rectangles and accessibility bounds before changing layout. Extend `tests/app_tests.rs:303-400,572-587` with focused controls and window resizing. Exit when all actions work at painted locations and correct feedback survives navigation without motion or clipping.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0059](../../backlog/B-0059-restore-player-keyboard-shortcuts-without-stealing-focus.md) · P1 | Restore player keyboard shortcuts without stealing focus | D-01 | All | Open Now Playing from Home. Press Space twice and each arrow once; verify actual state and configured offsets. Tab deliberately to the scrubber and type spaces in a note. Exercise a hardware keyboard on Android. |
| [B-0060](../../backlog/B-0060-align-player-hit-targets-and-fit-short-landscape-windows.md) · P1 | Align player hit targets and fit short landscape windows | D-02, UI-28, A5 | All | At 1280×800 press the center and label of each tool and the old displaced coordinates. Resize to 700×600 and 390×844. Rotate Android mid-track. All four tools are reachable once, cover contained and bottom controls usable. |
| [B-0061](../../backlog/B-0061-keep-feedback-above-the-right-layer-without-moving-content.md) · P2 | Keep feedback above the right layer without moving content | D-05, A19, A17, D-08 | All | Use Share, Sync now and car bookmark. Save a clip and open Book Options. Scroll Profile then check updates and clear cache. Feedback is visible, controls remain usable, no stray pause button and scroll anchor stays put. |
| [B-0062](../../backlog/B-0062-identify-the-book-and-label-chapter-time-clearly.md) · P2 | Identify the book and label chapter time clearly | D-06, D-16, A16 | All | Use missing cover, long German title, identical chapter names and no chapters. Switch scrubber mode, collapse and reopen. Book identity stays readable; chapter and book times agree with their ranges. |
| [B-0063](../../backlog/B-0063-add-the-missing-car-controls-and-text.md) · P2 | Add the missing car controls and text | D-12, A20 | All | While stationary, enter car mode in both orientations, use every action without cover art and exit. Confirm skip direction and duration, one saved bookmark and unchanged playback position on exit. |
| [B-0064](../../backlog/B-0064-make-chapter-navigation-and-sleep-options-truthful.md) · P2 | Make chapter navigation and sleep options truthful | UI-26, UI-27, P44, UI-41, A14 | All | Switch from 30 chapters to two to none. Test final chapter, decrement once, 90-minute preset, custom clock expiry and cancel. Compare displayed countdown and actual stop; no inert enabled control or ambiguous Done. |
| [B-0065](../../backlog/B-0065-keep-chips-sheets-and-bulk-actions-reachable-at-every-width.md) · P2 | Keep chips, sheets and bulk actions reachable at every width | D-13, D-14, A12, UI-29 | All | At 320 and 390 wide reach Finished, Up Next, all sleep presets and the last Narrator row. Test Ready and bulk selection in German at large text. At desktop widths inspect centering and keyboard reachability. |
| [B-0066](../../backlog/B-0066-keep-scrolling-content-and-desktop-chrome-distinct.md) · P2 | Keep scrolling content and desktop chrome distinct | A11, D-17, D-22 | All | Rotate, scroll Description under the top edge then return Home. No text collides with system or floating buttons, no idle dash. Hover each library tab, keyboard-focus it and pull to refresh on touch. |
| [B-0067](../../backlog/B-0067-stabilize-sign-in-errors-and-readable-profile-details.md) · P2 | Stabilize sign-in errors and readable Profile details | D-21, D-18 | All | Alternate invalid URL and credentials, edit with the keyboard open and retry. Test a long server URL and multi-unit totals in English and German. No stale error, inaccessible address or detached unit. |

<a id="stage-09"></a>

## 09 · Accessibility, themes and languages

Run with 08, repeat on every new screen. Verify actual OS preferences and measured rendering, not just theme tokens. Test keyboard and screen reader behavior after every overlay transition and check plurals in both catalogs. Exit when the same information and controls are available with magnification, keyboard, touch and speech.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0068](../../backlog/B-0068-match-system-bar-icons-to-the-effective-theme.md) · P1 | Match system bar icons to the effective theme | A2 | Android | Cross system light and dark with app Light, Dark and System, then wallpaper colors. Inspect time, battery and navigation icons on Profile, detail and player. No white on white or dark on dark. |
| [B-0069](../../backlog/B-0069-honor-system-text-size-across-the-interface.md) · P2 | Honor system text size across the interface | A4 | All | Compare body and header glyph measurements at 1.0, 1.3 and 2.0 after a live change and cold launch. Inspect every main surface, dialogs and long German text. Larger glyphs remain readable and actionable. |
| [B-0070](../../backlog/B-0070-expose-only-current-controls-with-meaningful-accessible-values.md) · P2 | Expose only current controls with meaningful accessible values | A8, UI-31, UI-40, A18, UI-48 | All | Navigate list to detail to player with TalkBack, desktop reader and browser accessibility tree. Try activating background rows. Traverse controls, clips, sort and Up Next; verify spoken values, one refresh action and focus restoration. |
| [B-0071](../../backlog/B-0071-use-legible-color-pairs-and-respect-system-contrast.md) · P2 | Use legible color pairs and respect system contrast | UI-30, UI-46 | All | Measure actual light, dark and high-contrast pairs on raised surfaces with bright and dark art. Normal text reaches 4.5:1, large text and essential graphical controls 3:1. Check opaque alternatives and wallpaper palette. |
| [B-0072](../../backlog/B-0072-increase-small-targets-and-show-editor-focus.md) · P2 | Increase small targets and show editor focus | UI-32, UI-47 | All | Inspect and tap timer steppers, presets, chapter apply and wide mini-player. Verify at least 44×44 logical hit areas, no neighbor activation, visible Tab focus and predictable reverse traversal. |
| [B-0073](../../backlog/B-0073-localize-errors-counts-semantics-and-queue-language.md) · P3 | Localize errors, counts, semantics and queue language | S41, UI-42, UI-43, UI-44, UI-45, OA-31, A15 | All | In English and German check 0, 1 and 2 sessions, days and queued titles, decimal speed, durations, invalid URL, rejected login and playback error. Compare visible and spoken labels and both catalogs including unused keys. |

<a id="stage-10"></a>

## 10 · Library discovery and statistics

After 01–02 and 07. Keep addition, listening time, release date and sequence separate. Reuse source and membership identity for links, filters and search. Compare a hand-ordered fixture with every shelf, query and drill-down. Local stats must stand on their own before session integration in 12, then be checked again against server history.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0074](../../backlog/B-0074-give-filter-a-real-filter-sheet.md) · P2 | Give Filter a real filter sheet | UI-19, D-04, OA-11 | All | Start unfiltered, combine two criteria, change sort and reopen Filter. Verify exact rows and counts, clear one then all, and recover from zero matches. Check both grid and list. |
| [B-0075](../../backlog/B-0075-rank-shelves-by-the-event-their-labels-describe.md) · P2 | Rank shelves by the event their labels describe | UI-15, UI-16, S30, OA-09, OA-12, OA-21 | All | Seed an old recently played title, new untouched title, missing year and ties. Compare Home, Listen, Continue and both sort directions after remote progress and restart. Include more items than the preview fits. Hide and restore an abandoned title; verify progress order in both directions. |
| [B-0076](../../backlog/B-0076-make-navigation-reveal-its-actual-destination.md) · P2 | Make navigation reveal its actual destination | UI-17, UI-18, OA-19, UI-38, UI-39 | All | From a stale Listen or Lists tab with a hiding filter, open a book then Show in Library. Check highlighted item, both See all links, Finished, repeated More and Back stack depth. |
| [B-0077](../../backlog/B-0077-search-beyond-loaded-title-strings.md) · P2 | Search beyond loaded title strings | OA-10 | All | Search for a term only in a description, accented contributor and chapter. Type rapidly, change source, go offline and restore. No cross-source result or stale query; identify limited offline results. |
| [B-0078](../../backlog/B-0078-navigate-series-in-reading-order.md) · P2 | Navigate series in reading order | OA-13 | All | Load volumes 10, 2, 1.5 and unnumbered in reverse order, including a book in two series. Open each link and compare sequence, recommendations and Continue series across restart. |
| [B-0079](../../backlog/B-0079-browse-individual-authors-narrators-and-genres.md) · P2 | Browse individual authors, narrators and genres | UI-37, OA-14, OA-27 | All | Use A with B, A alone, repeated names, multi-narrator credits and empty genre. Each link returns exactly the right works; index counts and offline fallback agree. |
| [B-0080](../../backlog/B-0080-measure-actual-listening-time-streaks-and-sessions.md) · P2 | Measure actual listening time, streaks and sessions | S29, UI-10, D-07, OA-20 | All | Cross midnight and a missed day with a controlled clock. Pause, resume, start a new title and play at 2× in background. Compare elapsed listening versus media progress, server history and restart without duplicate time. |

<a id="stage-11"></a>

## 11 · Updates and documented behavior

Start consent and ABI checks immediately after 00, independent of catalog work. Before closing 11, run the interim non-audio case in 12 on all three platforms alongside the setup guide. Keep the full media capability item open. Use private fake release listings and test-signed packages with disposable targets; validate an actual update on an isolated install. Reconcile setup and release claims after the relevant changes. Exit when installation respects consent, failures preserve the previous working version, and a new user can follow the documented flow on each target.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0081](../../backlog/B-0081-require-explicit-android-install-and-a-compatible-package.md) · P1 | Require explicit Android install and a compatible package | S10, S31 | Android | Present arm64-only, universal and x86_64 fixtures in different orders. Stage, background, quit and skip: zero installer invocations. Tap Update on compatible test devices and verify one explicit installer prompt, denial and recovery. |
| [B-0082](../../backlog/B-0082-retain-staged-updates-and-explain-manual-versus-automatic-mode.md) · P2 | Retain staged updates and explain manual versus automatic mode | S32, S33, UI-36 | Native | Stage a test release then fail a later check offline. Verify Update and Skip still work. On isolated Linux copies compare manual and automatic close behavior. On Android only explicit Update may launch installation. |
| [B-0083](../../backlog/B-0083-make-setup-and-release-promises-reproducible.md) · P2 | Make setup and release promises reproducible | S42, P48, UI-51, A21, OA-25, OA-32 | All | Follow the guide from clean profiles. Compare six overlapping local titles plus 54 server titles against 54 unique rows. Test short and long books just inside, on and outside the 5% or 180-second cap. Read server marks independently; correct differences or qualify the claim. |

<a id="stage-12"></a>

## 12 · Audiobookshelf integration and extensions

Before this stage, label unsupported podcast and ebook items and avoid routing them to empty audio sessions. After the relevant foundations: 01–02 for sessions, auth and events; 04 for browser offline storage; 07 and 10 for collections and new media; 05 for remote playback. Verify each [ABS capability](https://audiobookshelf.org/docs/documentation/introduction/) against the test server before choosing an API. Deliver one complete operation at a time, including permissions, disabled sync, offline recovery and second-client readback. Recheck earlier controls after expansion.

Decision, 2026-12-20: keep Linux, Android and web. Include permission-checked metadata edits, uploads and library management, private links by default, explicit public shares and RSS with expiry and revocation, in-app EPUB/PDF/CBZ/CBR, receivers and Android Auto. Exclude CarPlay because it requires a fourth target and an iOS host. An unavailable device or unresolved decision is blocked, not a pass. Drop scope only by explicit decision with a reason. Test private shares only on an isolated network.

| Item | Work | Audit IDs | Primary QA | Required result |
|---|---|---|---|---|
| [B-0084](../../backlog/B-0084-report-real-listening-sessions-and-close-them.md) · P1 | Report real listening sessions and close them | OA-04 | All | Use two clients, pause, seek, change speed and switch books. Compare server sessions, active device, total elapsed time and final position. Reconnect after interruption; no double counting or progress traffic with sync disabled. |
| [B-0085](../../backlog/B-0085-refresh-from-server-events-without-overwriting-local-work.md) · P2 | Refresh from server events without overwriting local work | OA-07 | All | While playing, change progress, add an item and delete another from client B. Interrupt events, reconnect and replay a duplicate. Verify one visible change per event, no lost local edit and unsubscribe on sign-out. |
| [B-0086](../../backlog/B-0086-browse-and-edit-server-collections-and-ordered-playlists.md) · P2 | Browse and edit server collections and ordered playlists | OA-05 | All | Create matching names locally and remotely, reorder two entries on another client, then try a read-only account. Verify persisted order, correct permissions, mixed books and episodes once available, unavailable rows, offline readback and no mutation of the local namesake. |
| [B-0087](../../backlog/B-0087-support-oidc-sign-in-and-scoped-api-keys.md) · P2 | Support OIDC sign-in and scoped API keys | OA-16 | All | Exercise successful, cancelled and expired login, wrong return context, revoked key, insufficient scope and reconnect. Confirm account boundaries, no secrets in UI history or diagnostics and normal password login still works. |
| [B-0088](../../backlog/B-0088-provide-real-offline-downloads-on-capable-browsers.md) · P2 | Provide real offline downloads on capable browsers | WEB-OFFLINE | Web | Pin a multi-track book on a secure origin, reload completely offline, seek and reconnect. Test quota exhaustion, eviction, two accounts, storage clearing and sync recovery. Verify no usable private bytes leak through shared caches. |
| [B-0089](../../backlog/B-0089-handle-podcasts-and-ebooks-as-distinct-media-types.md) · P2 | Handle podcasts and ebooks as distinct media types | OA-06 | All | Interim gate in 11: show ebook-only items and podcast libraries as unsupported, offer no audio Play, start no audio session and state the limits in the guide. Then in 12 use a podcast feed with two episodes, ebook-only EPUB, PDF and comic archives plus an audiobook with companion text. Resume each on another device. Check episode downloads, EPUB/PDF/CBZ/CBR support, unsupported formats, permissions and independent reading and listening positions. |
| [B-0090](../../backlog/B-0090-separate-private-item-links-from-public-shares-and-rss.md) · P3 | Separate private item links from public shares and RSS | SHARE | All | Use a private test server and disposable item. Compare authenticated links versus public access, revoke the test share and check expiry, RSS playback, denied permissions and no account token in links. |
| [B-0091](../../backlog/B-0091-plan-permission-aware-server-management-and-uploads.md) · P3 | Plan permission-aware server management and uploads | ADMIN | All | Use isolated admin and listener accounts. Edit metadata, upload a test item and manage a disposable library. Check cancellation, denied access, concurrent change, refresh on another client and preservation of the original on failure. |
| [B-0092](../../backlog/B-0092-extend-sleep-controls-and-distinguish-file-jumps.md) · P3 | Extend sleep controls and distinguish file jumps | OA-30, EXTEND, TRACK | All | Use chapters spanning two files. Compare chapter and file skips. Extend during fade, expire asleep, then disable motion access. Check volume restoration, no unexpected restart and manual extension with no sensor. |
| [B-0093](../../backlog/B-0093-evaluate-and-implement-receiver-and-automotive-playback.md) · P3 | Evaluate and implement receiver and automotive playback | CAST | All | Exercise a real receiver, network loss and local return, then Android Auto simulator and stationary hardware. Check title, controls, one active session and position. Document unsupported environments; no inert menu or claim of CarPlay support without a verified iOS host. |

## Integration and exit

1. For each row write a failing behavior check or preserve an observed before-state. Capture the fix and the inverse case (cancel, denied permission, offline, old data or repeat action). Keep focused regression tests with the change. Run affected callers and update the guide, translations and release notes when behavior changes.
2. Run a handoff circuit on the same disposable book: Linux → Android → web → Linux, then reverse it. Choose both Continue and Stay in independent runs, cross a chapter and a track, disconnect, restart, reconnect and read back from ABS. Repeat with a merged copy on native and with sync off. Compare visible position, actual audio, completion, pending queue and privacy boundaries.
3. Re-run the build and live matrix on the integrated candidate. Include clean install and upgrade, offline launch, two accounts, missing services, one short and one large book, actual sound, keyboard and touch, light and dark, English and German. Inspect browser console and network, desktop stderr, Android logs, media state and server readback. Capture unexplained warnings. Do not claim a pass from screenshots alone, test counts, demo playback, a skipped live test or an emulator substitute.
4. Keep sanitized run records under this plan’s `evidence/` during execution. One row per item, platform, state and size. Use **pass**, **fail**, **blocked** (state why) or **not run**. An unsupported capability needs an observed negative control. For each failure retain the exact input and expected versus actual result. Do not close any item without all relevant platform rows, inspected visual evidence and regression proof.

| Item / commit | Surface, build and data | State / size / theme / locale | Expected | Measured and result | Test or log | Screenshot / inspected |
|---|---|---|---|---|---|---|

5. After the integrated run for a change, remove the completed item, its one pointer and its plan row together. If it regresses after deletion, issue a fresh ID with the new reproduction and update the work order. Keep remaining dependencies and counts current; remove empty pointer files. Record the artifact deletion and reason in commit trailers. Run `just check-artifacts`. When every outcome has passed or been explicitly dropped and the integrated matrix is green, remove this plan and its evidence with the same trailer convention. Restore test settings and remove scoped test data and leases.
