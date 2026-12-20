---
document:
  type: "backlog-item"
  id: "B-0086"
  title: "Browse and edit server collections and ordered playlists"
  description: "Audit OA-05 — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["i18n/app/en.json", "src/api.rs", "src/model.rs", "src/state_library.rs", "src/views/library_listen.rs", "src/views/library_lists.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0086 · Browse and edit server collections and ordered playlists

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P2 · feature

## Evidence at 41c0f50

- **OA-05 · Capability review (static; runtime effect unverified).** Lists tab only manages local `CustomList` (`src/model.rs:108-113`, `src/state_library.rs:162-228`, `src/views/library_lists.rs`); no `/api/collections` or `/api/playlists` calls; favorites are local only (`src/state_library.rs:100-114`); "Listen" counts Favorites + Up Next as "collections" (`src/views/library_listen.rs:132`, `i18n/app/en.json:135-136`). [ABS reference](https://audiobookshelf.org/docs/documentation/libraries/common-content/playlists) [Collections](https://www.audiobookshelf.org/guides/collections)

## Resolution

Model permissions, remote IDs and playlist order separately from local lists and queue. Support create, add, remove, reorder where allowed, play and conflict recovery.

## Acceptance · Linux · Android · Web

Create matching names locally and remotely, reorder two entries on another client, then try a read-only account. Verify persisted order, correct permissions, mixed books and episodes once available, unavailable rows, offline readback and no mutation of the local namesake.
