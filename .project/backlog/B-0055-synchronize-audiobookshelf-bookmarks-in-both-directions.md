---
document:
  type: "backlog-item"
  id: "B-0055"
  title: "Synchronize Audiobookshelf bookmarks in both directions"
  description: "Audit OA-03, S38, OA-26 — Clips, lists and queue membership"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P1"
  scope: ["README.md", "src/api.rs", "src/state_library.rs", "src/state_sources.rs", "src/state_storage.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0055 · Synchronize Audiobookshelf bookmarks in both directions

[PLAN-0001 · 07 · Clips, lists and queue membership](../plans/0001-audit/plan.md#stage-07) · P1 · feature

## Evidence at 41c0f50

- **OA-03 · Capability review (static; runtime effect unverified).** `src/api.rs` has no bookmark POST/PATCH/DELETE; server bookmarks are only read at login/refresh and merged in (`src/api.rs:441,481-482`, `src/state_sources.rs:267-275`); local add/edit/delete only touches `self.bookmarks` + prefs (`src/state_library.rs:355-406`); `live_bookmarks` is stored but never read/written meaningfully (`src/state_storage.rs:40,88,213,364`). An imported mark may survive server deletion. [ABS reference](https://api.audiobookshelf.org/)

- **S38 · Source review (static; runtime effect unverified).** `src/state_sources.rs:267–275`, `src/state_library.rs:398–405`. Deletion only edits local preferences, while every refresh reimports the server mark. Either implement remote deletion or track local hides and explain the distinction.

- **OA-26 · Capability review (static; runtime effect unverified).** `README.md:31` is literally true, but bookmarks are ABS-synced data; no mention that clips never upload and server deletions never arrive.

## Resolution

Separate private notes from server marks. Implement explicit opt-in, reconcile create, rename and delete with durable retries and account boundaries. Preserve local precision when the server uses seconds. Document sharing and privacy.

## Acceptance · Linux · Android · Web

Use two clients. Create offline, edit online, delete on each side and reconcile in both orders. No reappearing deletions, duplicate retries, loss of private text or uploads when disabled. Verify the server record independently.
