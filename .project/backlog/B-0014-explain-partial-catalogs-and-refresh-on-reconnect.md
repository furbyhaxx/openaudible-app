---
document:
  type: "backlog-item"
  id: "B-0014"
  title: "Explain partial catalogs and refresh on reconnect"
  description: "Audit UI-20, A7, UI-50 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_network.rs", "src/state_sources.rs", "src/views/home.rs", "src/views/library_books.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0014 · Explain partial catalogs and refresh on reconnect

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P2 · bug

## Evidence at 41c0f50

- **UI-20 · Source review (static; runtime effect unverified).** `src/views/home.rs:119-123`; `src/views/library_books.rs:192-198`; `src/state_sources.rs:212-218,590-595,602-623`. Server-only startup and failed refresh can show “No audiobooks yet” or “Clear the active filter” with no active filter. Render loading, reconnect, retry, paused-source and genuinely empty states.

- **A7 · Android run.** Home header shows an “Offline” chip (`50-offline-launch.png`); Library shows no offline indicator and lists only 8 of 54 titles (6 local + 2 cached/downloaded) with no explanation (`60-offline-library-books.png`); after airplane mode off and 8 s wait, Library still shows 8 titles (`61-online-again.png`); only manual Home refresh restores 54 (`67-home-refreshed.png`). See the connectivity callback in `src/state_network.rs:29-39`.
  Additional evidence: [60-offline-library-books](../plans/0001-audit/evidence/60-offline-library-books.webp), [61-online-again](../plans/0001-audit/evidence/61-online-again.webp), [67-home-refreshed](../plans/0001-audit/evidence/67-home-refreshed.webp).

- **UI-50 · Source review (static; runtime effect unverified).** `src/views/settings.rs:444-470`; `src/state_sources.rs:590-595,616-621`. Long failures share one line with the source name; the only alternative is a transient toast. Give errors a wrapping row and actionable recovery.

## Resolution

Distinguish loading, empty, filtered, paused, failed and offline states. Give errors a readable detail and retry. Refresh stale enabled sources on reconnection without replacing good local rows.

## Acceptance · Linux · Android · Web

Start offline with a partial catalog, open Home and Library, reconnect without pulling. Counts return to the online baseline once, including the 8 versus 54 audit case where available. Test long errors and an empty account.
