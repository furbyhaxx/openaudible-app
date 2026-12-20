---
document:
  type: "backlog-item"
  id: "B-0006"
  title: "Isolate accounts and their retained files"
  description: "Audit S02, P06, OA-28 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/downloads.rs", "src/library_db.rs", "src/sources.rs", "src/state_downloads.rs", "src/state_sources.rs", "src/state_storage.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0006 · Isolate accounts and their retained files

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · bug

## Evidence at 41c0f50

- **S02 · Source review (static; runtime effect unverified).** `src/state_sources.rs:695–716`, `src/sources.rs:183–190,283–291`, `src/state_downloads.rs:406–424`, `src/library_db.rs:283–295`. Removal does not purge or isolate manifests, covers, bookmarks, favorites or queues. A new account using `srv-1` inherits complete downloads solely by matching that ID. Persist account-scoped stable identities and explicitly handle retained downloads on removal.

- **P06 · Source review (static; runtime effect unverified).** `src/state_sources.rs:695–720` removes credentials and catalog entries but neither downloads nor their jobs. `src/sources.rs:283–291` reuses source IDs; `src/state_downloads.rs:406–424` restores old manifests solely by enabled source ID. Removing `srv-1` and adding another account under that ID can expose previous books, and orphaned pins cannot be cleared via cache cleanup. Purge or explicitly retain downloads under permanent account-scoped identities.

- **OA-28 · Capability review (static; runtime effect unverified).** `src/state_sources.rs:695-716` removes credentials and positions but leaves downloads and bookmarks. `src/downloads.rs:197-221` counts pins separately and excludes them from automatic cache eviction, so a retained pin can outlive the removed source.

## Resolution

Use durable account and source identities. Migrate provable associations; quarantine ambiguous old manifests. Retire jobs and clean up owned covers, pins, links, lists and bookmarks only under the confirmed removal policy.

## Acceptance · Linux · Android · Web

Use two accounts with the same item ID. Download on A, remove it and add B. Restart offline and inspect B’s library, disk use, shortcuts and pending writes. No cross-account data or unmanaged pins; unrelated files remain intact.
