---
document:
  type: "backlog-item"
  id: "B-0059"
  title: "Restore player keyboard shortcuts without stealing focus"
  description: "Audit D-01 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state.rs", "src/views/player_controls.rs", "tests/app_tests.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0059 · Restore player keyboard shortcuts without stealing focus

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P1 · bug

## Evidence at 41c0f50

- **D-01 · Linux run.** `src/state.rs:645-664`, `src/views/player_controls.rs:84`: open Now Playing via the mini-player. Space did nothing and three Right presses moved 06:01 to 06:04 with slider focus. Home accepted Space. `tests/app_tests.rs:572` exercises fallback keys on Home, not focused player input.
  Captures: [times](../plans/0001-audit/evidence/times.webp).

## Resolution

Route play and configured skips in the player before implicit slider focus. Keep explicit slider adjustment, text editing and modal keyboard handling intact.

## Acceptance · Linux · Android · Web

Open Now Playing from Home. Press Space twice and each arrow once; verify actual state and configured offsets. Tab deliberately to the scrubber and type spaces in a note. Exercise a hardware keyboard on Android.
