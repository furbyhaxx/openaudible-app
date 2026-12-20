---
document:
  type: "backlog-item"
  id: "B-0056"
  title: "Prevent custom-list identity collisions"
  description: "Audit S21, UI-01 — Clips, lists and queue membership"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_library.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0056 · Prevent custom-list identity collisions

[PLAN-0001 · 07 · Clips, lists and queue membership](../plans/0001-audit/plan.md#stage-07) · P1 · bug

## Evidence at 41c0f50

- **S21 · Source review (static; runtime effect unverified).** `src/state_library.rs:168–176,189–199,204–210`. Create equally long A and B, delete A, then create C of equal length. B and C receive the same ID; rename/add targets the first, and delete removes both. Allocate stable unique IDs independent of current count and name length.

- **UI-01 · Source review (static; runtime effect unverified).** `src/state_library.rs:168-175,189-200`. IDs derive from list count and byte length. Create A and B, delete A, create C: B and C now share the same ID. Rename/add affects the first match; delete removes both. Use immutable unique IDs.

## Resolution

Replace count-derived IDs with durable unique IDs. Repair legacy collisions without dropping either membership set and preserve references where unambiguous.

## Acceptance · Linux · Android · Web

Create A and B, delete A, create C. Rename B, add different titles to each, restart and delete C. B survives. Repeat with a previously colliding saved pair.
