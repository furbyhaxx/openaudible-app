---
document:
  type: "backlog-item"
  id: "B-0058"
  title: "Keep queue order and collection counts meaningful"
  description: "Audit S39, UI-14, UI-35, OA-29 — Clips, lists and queue membership"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state.rs", "src/state_library.rs", "src/state_sources.rs", "src/views/library_books.rs", "src/views/library_listen.rs", "src/views/library_lists.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0058 · Keep queue order and collection counts meaningful

[PLAN-0001 · 07 · Clips, lists and queue membership](../plans/0001-audit/plan.md#stage-07) · P2 · bug

## Evidence at 41c0f50

- **S39 · Source review (static; runtime effect unverified).** `src/state.rs:114`, `src/views/library_books.rs:310–313`, `src/state_library.rs:62–69`. Selection is a `HashSet` and iteration order becomes listening order. Preserve selection order or displayed library order.

- **UI-14 · Source review (static; runtime effect unverified).** `src/state.rs:114`; `src/views/library_books.rs:310-313`; `src/state_library.rs:62-69`. Selected IDs come from a `HashSet`, then are appended in hash iteration order. Preserve selection order or displayed library order.

- **UI-35 · Source review (static; runtime effect unverified).** `src/views/library_lists.rs:53-69,155-163`; `src/state_library.rs:290-294`; `src/state_sources.rs:665-719`. Displayed counts use stored IDs while collection rows silently omit unavailable IDs. Pause/remove a source to produce a nonzero count leading to an empty collection. Show available counts or unavailable rows.

- **OA-29 · Capability review (static; runtime effect unverified).** `lists_count = s.custom_lists.len() + 2` (`src/views/library_listen.rs:132`) labels Favorites + Up Next as collections in `count.collections`.

## Resolution

Append selected titles in displayed order. Distinguish unavailable members and use consistent counts. Label local lists, favourites and queue as distinct concepts.

## Acceptance · Linux · Android · Web

Queue a sorted selection twice across restarts. Pause one source, open each collection, compare counts and visible or unavailable rows, then re-enable. No phantom empty collections or silent reordering.
