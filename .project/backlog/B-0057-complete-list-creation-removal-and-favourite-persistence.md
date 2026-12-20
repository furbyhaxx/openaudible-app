---
document:
  type: "backlog-item"
  id: "B-0057"
  title: "Complete list creation, removal and favourite persistence"
  description: "Audit S22, UI-11, S37, UI-12, S23, UI-13 — Clips, lists and queue membership"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_library.rs", "src/state_storage.rs", "src/views/browse.rs", "src/views/dialogs.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0057 · Complete list creation, removal and favourite persistence

[PLAN-0001 · 07 · Clips, lists and queue membership](../plans/0001-audit/plan.md#stage-07) · P2 · bug

## Evidence at 41c0f50

- **S22 · Source review (static; runtime effect unverified).** `src/views/dialogs.rs:336–375,412–417`, `src/state_library.rs:162–180`. The new-list dialog discards the IDs and always creates an empty list. Carry selected IDs through creation and insert them once.

- **UI-11 · Source review (static; runtime effect unverified).** `src/views/dialogs.rs:336-377,412-417`; `src/state_library.rs:162-180`. The transition drops the IDs and creates an empty list. Carry pending IDs through creation and complete the add operation.

- **S37 · Source review (static; runtime effect unverified).** `src/state_library.rs:162–221`, `src/views/browse.rs:241–246`, `src/views/dialogs.rs:336–366`. Books can be added and entire lists deleted, but membership cannot be edited in reverse. Add per-book and selected-item removal.

- **UI-12 · Source review (static; runtime effect unverified).** `src/views/browse.rs:241-246,294-305`; `src/views/dialogs.rs:234-298`; `src/state_library.rs:198-221`. Users can add books or delete the entire list, but cannot remove an individual entry. Add contextual removal and undo.

- **S23 · Source review (static; runtime effect unverified).** `src/views/dialogs.rs:343–353`, `src/state_library.rs:100–110`. Bulk addition modifies the vector and reports success without saving, unlike individual additions. Persist through the same state action before reporting success.

- **UI-13 · Source review (static; runtime effect unverified).** `src/views/dialogs.rs:343-353`; `src/state_library.rs:100-110`; `src/state_storage.rs:312-334`. Add to List → Favorites skips preference persistence, unlike the regular favorite action. Changes rely on another save or graceful close. Share a persisted bulk-add handler.

## Resolution

Carry selected IDs through new-list creation, add individual and bulk removal with undo, and save bulk favourites through the normal action.

## Acceptance · Linux · Android · Web

Select three books, create a list and open it. Remove one, undo, then remove two. Bulk-favourite and restart immediately. Check exact membership, no duplicates, and cancel creates nothing.
