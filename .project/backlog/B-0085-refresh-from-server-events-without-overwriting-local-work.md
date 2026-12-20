---
document:
  type: "backlog-item"
  id: "B-0085"
  title: "Refresh from server events without overwriting local work"
  description: "Audit OA-07 — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["src/api.rs", "src/state_network.rs", "src/state_sources.rs", "src/views/home.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0085 · Refresh from server events without overwriting local work

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P2 · feature

## Evidence at 41c0f50

- **OA-07 · Capability review (static; runtime effect unverified).** `src/state_network.rs:29-38,119-143`, `src/views/home.rs:151-153` and `src/state_sources.rs:635-663` provide refresh and position checks, not a subscription to ABS library and listening events. This is separate from basic connectivity recovery. Reuse the existing reconnect refresh path for missed events rather than scheduling a second fetch.

Check the [ABS API reference](https://api.audiobookshelf.org/) against the deployed server version and permissions. This is a proposed capability, not proof of endpoint support.

## Resolution

Subscribe per authenticated source to supported library, progress and current-playback events. Reconcile missed changes on reconnect, coalesce duplicates and retain manual refresh as recovery.

## Acceptance · Linux · Android · Web

While playing, change progress, add an item and delete another from client B. Interrupt events, reconnect and replay a duplicate. Verify one visible change per event, no lost local edit and unsubscribe on sign-out.
