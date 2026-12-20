---
document:
  type: "backlog-item"
  id: "B-0022"
  title: "Avoid rewriting the whole index on backgrounding"
  description: "Audit S35 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/library_db.rs", "src/state.rs", "src/state_storage.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0022 · Avoid rewriting the whole index on backgrounding

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P2 · bug

## Evidence at 41c0f50

- **S35 · Source review (static; runtime effect unverified).** `src/state.rs:306–315`, `src/state_storage.rs:269–276,292–309,312–336`, `src/library_db.rs:264–271`. Every background transition clones the full local index, clones it again, serializes and writes it before returning, even when only progress changed. Flush the small dirty progress snapshot separately and avoid rewriting unchanged indexes.

## Resolution

Flush small dirty position records separately. Serialize index writes only after catalog changes; coordinate close with pending saves.

## Acceptance · Linux · Android · Web

Compare a large unchanged library before and after ten background transitions. Measure write count and latency, verify no full-index writes for progress alone and restore the final seek after forced exit.
