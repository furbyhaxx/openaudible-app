---
document:
  type: "backlog-item"
  id: "B-0053"
  title: "Restore saved and legacy clips before the first write"
  description: "Audit S03, S40 — Clips, lists and queue membership"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_sources.rs", "src/state_storage.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0053 · Restore saved and legacy clips before the first write

[PLAN-0001 · 07 · Clips, lists and queue membership](../plans/0001-audit/plan.md#stage-07) · P1 · bug

## Evidence at 41c0f50

- **S03 · Source review (static; runtime effect unverified).** `src/state_storage.rs:211–213,410–421`, `src/state_sources.rs:267–278,378–387`. Persisted bookmarks are copied into storage but not the active list. The first server catalog saves the active server bookmarks **before** rebuilding and restoring local ones, overwriting the saved copy. Hydrate bookmarks before any possible save and separate local from imported marks.

- **S40 · Source review (static; runtime effect unverified).** `src/state_storage.rs:129–133,211–213,362–364`, `src/state_sources.rs:378–387`. They round-trip through preferences but no consumer loads them. Migrate by matching account and source, then remove dead storage.

## Resolution

Hydrate local clips before importing server data or saving settings. Migrate legacy marks once using a verified account mapping. Preserve unresolved legacy records for recovery.

## Acceptance · Linux · Android · Web

Start with local, imported and legacy marks on a server-only profile. Refresh immediately, restart twice, then sign in as another account. No lost, duplicated or cross-account notes.
