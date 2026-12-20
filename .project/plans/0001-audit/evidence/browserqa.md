# Browser QA Evidence (B-0087, B-0088)

Target: Web release bundle (`scripts/web-bundle.sh --release`) served via isolated `scripts/qa-lab.sh` (`ROUTER_BASE_PATH=`, local test Audiobookshelf + local test OIDC IdP, Chromium headless via Playwright). No user credentials, tokens, or public URLs stored.

## Verified Code & Test Checks

- `cargo test --lib api::oidc`: `3 passed; 0 failed` (`oidc_debug_output_never_reveals_secrets`, `pkce_s256_matches_rfc_7636_appendix_b`, `callback_validation_enforces_target_state_expiry_and_errors`).
- `cargo test --test oidc_tests`: `6 passed; 0 failed` (`web_oidc_url_targets_auth_openid_with_callback_query`, `client_oidc_pkce_refresh_password_and_scoped_api_key_roundtrips`, `password_login_still_creates_password_source`, `onboarding_ui_adapts_to_server_auth_methods_and_api_key_toggle`, `loopback_listener_handles_favicon_non_get_callback_cancel_and_timeout`, `scoped_api_key_insufficient_scope_and_reconnect_account_boundaries`).
- `scripts/web-bundle.sh <out> --release`: built `app_bg.wasm` cleanly with `oa-offline.js`, `oa-media-sw.js`, and `oidc-callback.html`.

## B-0087: OIDC, API Key Scoping, and Auth Boundaries (Playwright Chrome)

- Discovery & UI: OIDC button `Login with QA OIDC` rendered alongside password login when server advertises `authMethods: ["local", "openid"]`.
- Popup / user cancellation:
  - Closing OIDC popup manually -> `OpenID sign-in was cancelled.`
  - Clicking app `Cancel` button -> `OpenID sign-in was cancelled.`
  - IdP `error=Unauthorized` redirect to `/login/?error=Unauthorized&autoLaunch=0` -> surfaced clean rejection without entering app.
- Happy-path web OIDC sign-in:
  - Completed authorization code + PKCE exchange via `/oidc-callback.html`, received session, selected `QA Audiobooks`, entered Library (`pageErrors: []`).
- Same-origin & callback security boundaries:
  - Different-origin server OIDC rejected cleanly with same-origin error (`onboarding.oidc_web_same_origin`).
  - Cross-source `postMessage` spoof ignored while awaiting real popup callback.
  - Wrong-path callback rejected with `onboarding.oidc_wrong_context`.
- Reconnect account identity boundary:
  - Reconnect as different user (`qa-b` while source belongs to `qa-a`) rejected; reconnect as `qa-a` succeeded.
- Scoped & revoked API keys + password login coexistence:
  - Read-only `qa-ro` key (`canDownload: false`) hides `Download` on book detail.
  - Revoking API key triggers `Sign-in required` / `Sign in again` on `Refresh`.
  - Standard username/password login continues working alongside OIDC.

## B-0088: Browser Storage Denial, Offline Playback, Transfer Failures, Quota, 401, Multi-Account (Playwright Chrome)

- Real Chrome site-data block (`profile.default_content_setting_values.cookies = 2`):
  - Startup showed `Offline storage is unavailable...` toast; `Download` hidden on detail; `Play` reported Service Worker permission error cleanly without unhandled exceptions.
- OPFS + `localStorage` denied (`SecurityError`) with Service Worker allowed:
  - Startup showed `Offline storage is unavailable...` toast; `Download` hidden; streaming playback still succeeded (`Pause` active).
- Mid-transfer drop & resume:
  - Aborting track 2 request (`**/api/items/*/file/*`) surfaced `Download incomplete`; retrying resumed and completed (`Downloaded`); `CacheStorage` (`oa-shell-*`, 20 entries) contained zero audio/API paths.
- Offline reload & reconnect:
  - With `offline = true` after `page.reload()`, downloaded book remained `Downloaded` and played (`Pause` active); going online and completing `Sign in again` restored live sync.
- `QuotaExceededError` during download:
  - Partial OPFS book directory cleaned up (`oa-books-v1` contained only prior completed book, 0 orphaned partial dirs).
- `401 Unauthorized` during download `prepare` (`GET /api/items/*?expanded=`) and `pin` (`GET /api/items/*/file/*`):
  - Both paths expired the source session (`Audiobookshelf rejected these credentials...` toast and `Sign in again` shown on Profile).
- Two-account isolation & source removal cleanup:
  - Added second server account; clicking `Remove permanently` on first account deleted both its complete `pins` OPFS folder and prior failed partial OPFS folder (`oa-books-v1` empty afterward, `locks: {held:[], pending:[]}`).
- Mid-session storage denial:
  - Denying `navigator.storage.getDirectory` during an active session triggered `Offline storage is unavailable...` toast and hid `Download`.
- Console/page errors: `pageErrors: []` across all scenarios.

## Fixes Landed (commit `7c1617469a9f647154551ba3409ad75542957ef6`)

- `scripts/qa-lab.sh`: pass `-e ROUTER_BASE_PATH=` to Audiobookshelf container so root-hosted `/oidc-callback.html` redirects are accepted.
- `src/api/oidc.rs` & `tests/oidc_tests.rs`: parse `error` query param via `Url` in `LoopbackListener::wait`; added tests for `web_oidc_url` and error callback query.
- `web/oa-offline.js` & `src/state_web_downloads.rs`: emit typed `UnauthorizedError`/`ForbiddenError` on HTTP 401/403 during chunk fetch; wrap `tracks` write inside `QuotaExceededError` directory cleanup; guard missing `complete` in `openBook()`; add `forgetSource(prefix)` to purge complete and partial OPFS folders on source removal; release orphaned Blob URLs on superseded/expired `play_downloaded()`.
