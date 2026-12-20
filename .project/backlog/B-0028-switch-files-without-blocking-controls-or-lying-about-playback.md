---
document:
  type: "backlog-item"
  id: "B-0028"
  title: "Switch files without blocking controls or lying about playback"
  description: "Audit P03, P16 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/player.rs", "src/player_local.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0028 · Switch files without blocking controls or lying about playback

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **P03 · Source review (static; runtime effect unverified).** `src/player.rs:427–439,655–657,708–710` calls synchronous SAF resolution from seek and track-end polling. `src/player_local.rs:52–60` copies the entire document before returning. Move resolution to a fenced worker and prefetch the next file.

- **P16 · Source review (static; runtime effect unverified).** `src/player.rs:413–438,633–657` sets the position to the next offset before reopening; on synchronous failure it records an error but leaves the ended player and playing transport in place. Subsequent polls repeat the transition. Pause atomically on failure and preserve a retryable target.

## Resolution

Prepare SAF copies off the UI thread, prefetch the next track and discard stale completions. Commit offsets after open succeeds; stop on error with a retry target.

## Acceptance · Linux · Android

Use a slow provider, seek across files and press Pause during copy. Fail the next file at natural end and retry. Controls respond, audio never restarts after cancellation and a failed transition reports paused once.

**Web control.** Delay a streamed next track; Pause must still win. No Android permission prompt.
