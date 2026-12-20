---
document:
  type: "backlog-item"
  id: "B-0074"
  title: "Give Filter a real filter sheet"
  description: "Audit UI-19, D-04, OA-11 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/dialogs.rs", "src/views/library_books.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0074 · Give Filter a real filter sheet

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · bug

## Evidence at 41c0f50

- **UI-19 · Source review (static; runtime effect unverified).** `src/views/library_books.rs:23-43,170-176`. With no filters the button duplicates Sort; with filters it silently clears them and is labeled only by a number. Provide filter options or a clearly labeled reset action.

- **D-04 · Linux run.** `src/views/library_books.rs:22-42` and `src/views/dialogs.rs:106-170`: tapping Filter opened Sort by; with an active filter the same pill showed a bare count and cleared it. At 390×844 the final Narrator row was tight against the edge and scrolling did not reveal more (`phone-13-filter.png`, `phone-14-filter-scrolled.png`).
  Captures: [phone-13-filter](../plans/0001-audit/evidence/phone-13-filter.webp).

- **OA-11 · Capability review (static; runtime effect unverified).** `src/views/library_books.rs:23-43`: with no active filter, pressing "Filter" sets `ActiveDialog::Sort`; with active filter it resets instead of offering filters. No filter sheet exists; only 3 progress pills + source pills.

## Resolution

Separate filtering, sorting and explicit reset. Combine progress, source, downloaded status, contributor, series, genre, tag, language, publisher, decade and ebook-only status where available. Announce count and active criteria.

## Acceptance · Linux · Android · Web

Start unfiltered, combine two criteria, change sort and reopen Filter. Verify exact rows and counts, clear one then all, and recover from zero matches. Check both grid and list.
