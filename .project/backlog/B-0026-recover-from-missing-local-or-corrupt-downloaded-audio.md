---
document:
  type: "backlog-item"
  id: "B-0026"
  title: "Recover from missing local or corrupt downloaded audio"
  description: "Audit S26, P13, P27 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["CHANGELOG.md", "src/player.rs", "src/player_local.rs", "src/state.rs", "src/state_downloads.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0026 · Recover from missing local or corrupt downloaded audio

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **S26 · Source review (static; runtime effect unverified).** `src/state_network.rs:480–494,527–541`, `src/state_downloads.rs:360–395`. The fallback requires an authenticated client before trying `play_server`, although `play_server` itself supports fully offline downloads first. Attempt the saved copy before requiring credentials.

- **P13 · Source review (static; runtime effect unverified).** `src/player_local.rs:23–26` returns native paths without checking readability, and `src/player.rs:721–729` constructs the asynchronous player and always returns success. Later file-open failures reach `src/player.rs:624–630` and `src/state.rs:759–767`, not the fallback at `src/state_network.rs:441–467`. Missing or inaccessible files therefore stop playback despite `CHANGELOG.md:19`. Route asynchronous source failures through the same fallback, preserving position.

- **P27 · Source review (static; runtime effect unverified).** Downloaded server files use `Source::Local` (`src/state_downloads.rs:363–395`); failed verification at `src/state_network.rs:327–355` looks for a scanned local book, which server downloads lack, then calls `play_book` on the same still-complete manifest. Invalidate the failed downloaded track and offer repair or streaming.

## Resolution

Route synchronous and late backend errors through one bounded fallback. Try a valid download before requiring a session. Invalidate failed cache data, run progress preflight and offer stream or repair.

## Acceptance · Linux · Android

Remove a local file after selection. Try a complete download without credentials, a corrupt copy while online and all copies unavailable offline. Keep position; no repeated open loop or false playing state.

**Web control.** Invalidate a stream mid-play and verify a bounded retry and correct error. Repeat with damaged browser media once supported.
