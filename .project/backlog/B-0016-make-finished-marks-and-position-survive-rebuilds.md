---
document:
  type: "backlog-item"
  id: "B-0016"
  title: "Make finished marks and position survive rebuilds"
  description: "Audit S05, S06, UI-25 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/player.rs", "src/state.rs", "src/state_library.rs", "src/state_sources.rs", "src/state_storage.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0016 · Make finished marks and position survive rebuilds

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P1 · bug

## Evidence at 41c0f50

- **S05 · Source review (static; runtime effect unverified).** `src/state.rs:814–831`, `src/state_library.rs:124–147`, `src/state_sources.rs:318–345,368–376`. Ordinary server playback and finished actions update visible books/detail cache, not `source_books`; only merged twins get that update. Toggling another source or completing a local scan rebuilds from stale values, which can subsequently overwrite saved progress. Keep one authoritative progress projection and apply it on every rebuild.

- **S06 · Source review (static; runtime effect unverified).** `src/state_library.rs:116–147`, `src/state.rs:814–830`, `src/state_storage.rs:312–315`, `src/views/player_panels.rs:213–239`. The action resets the catalog but leaves the player at its old position, often within the finish margin. Closing, seeking or the next tick writes it back and marks it finished again. The player menu also reads the stale loaded `Book.finished`. Reconcile the transport, catalog and explicit mark atomically.

- **UI-25 · Source review (static; runtime effect unverified).** `src/views/player_panels.rs:213-239`; `src/player.rs:128-129`; `src/state_library.rs:124-147`; `src/state.rs:814-830`. The overflow menu reads the player’s book snapshot; marking updates the catalog and detail copies, not that snapshot. Read canonical finished state and reconcile the active position.

## Resolution

Apply explicit marks and transport changes through one authoritative projection for source rows, details, player, preferences and outbound sync. Distinguish unfinished from replay.

## Acceptance · Linux · Android · Web

Mark a loaded book unfinished at 99%, pause, switch sources, rescan and restart. All surfaces agree and the next tick cannot undo it. Mark finished mid-book, replay, and repeat with sync disabled.
