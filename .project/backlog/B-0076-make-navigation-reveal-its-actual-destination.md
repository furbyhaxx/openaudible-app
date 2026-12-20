---
document:
  type: "backlog-item"
  id: "B-0076"
  title: "Make navigation reveal its actual destination"
  description: "Audit UI-17, UI-18, OA-19, UI-38, UI-39 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state.rs", "src/views/browse.rs", "src/views/detail.rs", "src/views/dialogs.rs", "src/views/home.rs", "src/views/library_listen.rs", "src/views/mod.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0076 · Make navigation reveal its actual destination

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · bug

## Evidence at 41c0f50

- **UI-17 · Source review (static; runtime effect unverified).** `src/views/detail.rs:93-101`; `src/state.rs:436-440,211`. The action discards the book ID and only selects Library, whose default is Listen. Open Audiobooks, resolve conflicting filters and reveal the target.

- **UI-18 · Source review (static; runtime effect unverified).** `src/views/home.rs:104-110`; `src/views/library_listen.rs:111-117`; `src/state.rs:436-440`. The home action only selects Library, unlike the Listen equivalent. Route both to an unfiltered recently-added listing.

- **OA-19 · Capability review (static; runtime effect unverified).** Button only calls `s.select_tab(AppTab::Library)` (`src/views/detail.rs:93-101`). If a filter or other subtab is active the book may not be visible.

- **UI-38 · Source review (static; runtime effect unverified).** `src/views/browse.rs:198-203`; `src/views/dialogs.rs:511`. These are its only references; the Finished pill uses a separate filter. Expose the collection or remove the redundant route.

- **UI-39 · Source review (static; runtime effect unverified).** `src/views/mod.rs:197-207`; `src/views/detail.rs:103-122`; `src/views/dialogs.rs:217-223`; `src/state.rs:442-446`. Two controls open the same menu, whose Book Details action pushes the current book again. Make the menu context-aware.

## Resolution

Pass the target through Show in Library, resolve conflicting filters and reveal the row. Route See all to the right sorted view, consolidate Finished and prevent detail self-push.

## Acceptance · Linux · Android · Web

From a stale Listen or Lists tab with a hiding filter, open a book then Show in Library. Check highlighted item, both See all links, Finished, repeated More and Back stack depth.
