---
document:
  type: "backlog-item"
  id: "B-0084"
  title: "Report real listening sessions and close them"
  description: "Audit OA-04 — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P1"
  scope: ["src/api.rs", "src/player.rs", "src/state_progress.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0084 · Report real listening sessions and close them

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P1 · feature

## Evidence at 41c0f50

- **OA-04 · Capability review (static; runtime effect unverified).** `start_play_session` posts hardcoded `deviceInfo` with no deviceName/version (`src/api.rs:292-298`) and `PlaySession` is stored only in memory (`src/player.rs:36-37`); no call to session sync/close endpoints anywhere; progress is only PATCHed to `/api/me/progress` (`src/state_progress.rs:175, 385-421`; `src/api.rs:312-335`). Session attribution and duration require a server readback. [ABS reference](https://audiobookshelf.org/docs/documentation/server-management/listening-sessions)

## Resolution

Retain the session ID, use a stable pseudonymous device identity and send measured deltas. Close on switch, finish and stop. Reconcile offline sessions without duplicates or overriding disabled sync.

## Acceptance · Linux · Android · Web

Use two clients, pause, seek, change speed and switch books. Compare server sessions, active device, total elapsed time and final position. Reconnect after interruption; no double counting or progress traffic with sync disabled.
