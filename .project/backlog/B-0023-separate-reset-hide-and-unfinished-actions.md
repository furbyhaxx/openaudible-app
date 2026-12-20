---
document:
  type: "backlog-item"
  id: "B-0023"
  title: "Separate reset, hide and unfinished actions"
  description: "Audit OA-22 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["src/api.rs", "src/state_progress.rs", "src/views/dialogs.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0023 · Separate reset, hide and unfinished actions

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P2 · feature

## Evidence at 41c0f50

- **OA-22 · Capability review (static; runtime effect unverified).** No action in book menu or player overflow (`src/views/dialogs.rs:213-324`, `src/views/player_panels.rs:213-323`); progress sync payload only sends `currentTime/duration/progress/isFinished/markAsFinishedTimeRemaining` (`src/api.rs:320-332`).

Check the [ABS API reference](https://api.audiobookshelf.org/) against the deployed server version and permissions. This is a proposed capability, not proof of endpoint support.

## Resolution

Add distinct progress reset and hide-from-Continue actions with explicit scope, undo or confirmation and offline reconciliation. Preserve unrelated notes.

## Acceptance · Linux · Android · Web

Hide a partially played book and restore it, then reset it offline and reconnect. Verify Continue, Library, clips, server state and the sync-off variant independently.
