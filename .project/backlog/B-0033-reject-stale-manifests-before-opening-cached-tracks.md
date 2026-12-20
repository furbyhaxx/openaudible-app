---
document:
  type: "backlog-item"
  id: "B-0033"
  title: "Reject stale manifests before opening cached tracks"
  description: "Audit P09 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/player.rs", "src/state_downloads.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0033 · Reject stale manifests before opening cached tracks

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P1 · bug

## Evidence at 41c0f50

- **P09 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:223–230` never refreshes an existing streaming manifest, yet enqueues indexes from the new session; `:254–259` indexes the old track vector unchecked. A changed server track list can produce an out-of-bounds panic or use old audio via `src/player.rs:685–690`. Reconcile the session before opening cached tracks and fence jobs by manifest generation.

## Resolution

Compare the current item revision, track identity, count and offsets before reusing files. Retire stale workers and use checked indexing.

## Acceptance · Linux · Android

Change the server list from one to three tracks, reorder, replace and shrink it. Complete an old job last. Only current bytes may play; no crash or mismatched manifest.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
