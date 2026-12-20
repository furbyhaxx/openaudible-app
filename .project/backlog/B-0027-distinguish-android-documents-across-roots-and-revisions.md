---
document:
  type: "backlog-item"
  id: "B-0027"
  title: "Distinguish Android documents across roots and revisions"
  description: "Audit P02, P46 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/local/scan.rs", "src/player_local.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0027 · Distinguish Android documents across roots and revisions

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **P02 · Source review (static; runtime effect unverified).** `src/player_local.rs:41-51` caches by relative display path. `src/local/scan.rs:523-527,606-614` can distinguish provider, size and modification time. Two roots containing Book/01.mp3 or a replacement under one name can resolve to old bytes.

- **P46 · Source review (static; runtime effect unverified).** `src/player_local.rs:55–63` ignores the rename result and returns a potentially nonexistent path. Propagate the error, remove incomplete temporary files and allow fallback.

## Resolution

Key materialized audio by provider, document identity and revision. Publish only after verified copy and rename, clean up failed temporaries and surface errors.

## Acceptance · Linux · Android

On Android select two roots with different audio at Book/01.mp3. Alternate, replace one in place, deny access and fail the rename. Check audible identity and recovery. On Linux use two distinct paths as control.

**Web control.** Alternate same-named server tracks from different libraries. Verify the right bytes and no SAF action.
