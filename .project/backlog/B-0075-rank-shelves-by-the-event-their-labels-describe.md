---
document:
  type: "backlog-item"
  id: "B-0075"
  title: "Rank shelves by the event their labels describe"
  description: "Audit UI-15, UI-16, S30, OA-09, OA-12, OA-21 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/model.rs", "src/state_sources.rs", "src/views/home.rs", "src/views/library_listen.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0075 · Rank shelves by the event their labels describe

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · bug

## Evidence at 41c0f50

- **UI-15 · Source review (static; runtime effect unverified).** `src/views/home.rs:119-139`; `src/views/library_listen.rs:12-13`; `src/state_sources.rs:348-353`. Both sections take the front of the merged catalog, which prioritizes in-progress books ahead of date. Sort these sections independently by addition date.

- **UI-16 · Source review (static; runtime effect unverified).** `src/model.rs:247-250`; `src/views/home.rs:14,26-31`. It prioritizes progress status and catalog addition date rather than last listened time. Older recently played books can be buried. Track activity timestamps.

- **S30 · Source review (static; runtime effect unverified).** `src/model.rs:247–250`, `src/state_sources.rs:348–353,723–735`. In-progress titles are sorted by `added_at`; local `updated_at` is recorded but never used, and server progress timestamps are discarded from the catalog. Store and sort by meaningful activity timestamps.

- **OA-09 · Capability review (static; runtime effect unverified).** Merged catalog always sorts `in_progress()` first then `added_at` (`src/state_sources.rs:348-352`); Home "Recently added" and Library Listen "Recently Added" just take the first 3/12 items of `s.books` (`src/views/home.rs:125-138`, `src/views/library_listen.rs:13,119-125`).

- **OA-12 · Capability review (static; runtime effect unverified).** `src/model.rs:180-205,247-262` uses progress status then addition date for Recent Activity. Release sorting compares raw year strings, which can misorder nonstandard or missing years. Narrator has only one direction.

- **OA-21 · Capability review (static; runtime effect unverified).** Home shows first in-progress hero + up to 6 more in catalog order (`src/views/home.rs:26-48`); no sort by recency, no abandoned shelf, no "continue series" shelf. Library Listen "Continue Listening" takes first 3 (`src/views/library_listen.rs:12,34-40`).

## Resolution

Separate added time, last listened, release date and series order. Persist activity timestamps, parse years and define missing-value and tie order. Offer both narrator directions, a progress sort, all Continue items and a way to find hidden or abandoned titles again.

## Acceptance · Linux · Android · Web

Seed an old recently played title, new untouched title, missing year and ties. Compare Home, Listen, Continue and both sort directions after remote progress and restart. Include more items than the preview fits. Hide and restore an abandoned title; verify progress order in both directions.
