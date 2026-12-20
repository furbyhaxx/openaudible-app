---
document:
  type: "backlog-item"
  id: "B-0031"
  title: "Stop queued playback at an expired timer"
  description: "Audit P43 — Playback intent and track transitions"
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

# B-0031 · Stop queued playback at an expired timer

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **P43 · Source review (static; runtime effect unverified).** `src/player.rs:641–648` clears expired timers while paused, but `src/state.rs:792–795` can already have dispatched the next book. `src/state_network.rs:425–450,551–568` accepts the pending completion without checking the expired deadline. Fence pending queue activations using the timer deadline.

## Resolution

Bind automatic queue activation to the original deadline. Recheck it after async preparation and before starting media, retaining the queued item on expiry.

## Acceptance · Linux · Android · Web

Delay the next book across expiry, then repeat just before expiry and with a user-initiated Play. Only automatic starts after expiry are suppressed. Check with screen asleep on Android.
