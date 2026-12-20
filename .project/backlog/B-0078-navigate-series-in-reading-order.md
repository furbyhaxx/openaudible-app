---
document:
  type: "backlog-item"
  id: "B-0078"
  title: "Navigate series in reading order"
  description: "Audit OA-13 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["src/api.rs", "src/model.rs", "src/state_library.rs", "src/views/browse.rs", "src/views/detail.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0078 · Navigate series in reading order

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · feature

## Evidence at 41c0f50

- **OA-13 · Capability review (static; runtime effect unverified).** `src/model.rs:66-72` splits the display string on “ #”. `src/api.rs:562-574` omits structured sequence. `src/views/browse.rs:210-215` follows catalog order and `src/views/detail.rs:215-224,255-261` has no series link. Recommended Next excludes the current, queued and finished books but takes the first six remaining, without series ordering (`src/state_library.rs:338-349`).

Check the [ABS API reference](https://api.audiobookshelf.org/) against the deployed server version and permissions. This is a proposed capability, not proof of endpoint support.

## Resolution

Preserve series identities, memberships and sequence. Link the detail credit and rank next-in-series ahead of unrelated suggestions. Define missing and fractional ordering.

## Acceptance · Linux · Android · Web

Load volumes 10, 2, 1.5 and unnumbered in reverse order, including a book in two series. Open each link and compare sequence, recommendations and Continue series across restart.
