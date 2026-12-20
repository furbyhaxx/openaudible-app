---
document:
  type: "backlog-item"
  id: "B-0042"
  title: "Checkpoint background listening without a timer"
  description: "Audit P05 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/player.rs", "src/state.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0042 · Checkpoint background listening without a timer

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P1 · bug

## Evidence at 41c0f50

- **P05 · Source review (static; runtime effect unverified).** `src/player.rs:309-315,547-562` has a timer watchdog and schedules regular wakes, but `src/state_network.rs:21-25` notes frame polling can stop when locked. `src/state.rs:768-791` caps each accounting interval at five seconds. Whether a long lock actually misses saves depends on wake delivery; measure it separately from timer expiry.

## Resolution

Provide bounded periodic position and elapsed-time checkpoints independent of render ticks. Stop work when paused; handle interruptions, speed changes and system suspension.

## Acceptance · Linux · Android

Play with the screen off and no timer for several save intervals. Verify server checkpoints and local recovery after process death. Pause for another interval: no inflated listening time or busy polling.

**Web control.** Background then restore a tab. Verify visibility checkpoints and paused intervals. Record suspension rather than assuming a running background timer.
