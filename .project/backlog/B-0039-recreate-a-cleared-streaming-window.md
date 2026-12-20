---
document:
  type: "backlog-item"
  id: "B-0039"
  title: "Recreate a cleared streaming window"
  description: "Audit P24 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_downloads.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0039 · Recreate a cleared streaming window

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P2 · bug

## Evidence at 41c0f50

- **P24 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:151–161,204–209` forgets manifests but leaves `around` intact. Switching to local playback, clearing cache, then replaying the same server track hits the early return. Invalidate the remembered window when switching sources, clearing or evicting.

## Resolution

Invalidate remembered cache windows on source switch, clear and eviction. Check actual presence before skipping prefetch.

## Acceptance · Linux · Android

Stream track 2, switch to a local title, clear and return to track 2. The current and next tracks are cached again once. Repeat after eviction.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
