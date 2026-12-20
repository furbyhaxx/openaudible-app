---
document:
  type: "backlog-item"
  id: "B-0018"
  title: "Make Continue and Stay apply exactly what they show"
  description: "Audit S08, S15, S16 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_network.rs", "src/state_progress.rs", "src/state_sources.rs", "src/views/detail.rs", "src/views/dialogs.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0018 · Make Continue and Stay apply exactly what they show

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P1 · bug

## Evidence at 41c0f50

- **S08 · Source review (static; runtime effect unverified).** `src/state_progress.rs:452-499` seeks a loaded ID on Continue and `src/state_sources.rs:253-260` restores saved positions. An ordinary refresh alone is not proof of rollback. Test the overlap initiated by `src/state_network.rs:140-142`, especially a hidden server ID where an older nonzero local cursor can win on rebuild (`src/state_sources.rs:333-341`).

- **S15 · Source review (static; runtime effect unverified).** `src/views/detail.rs:616–622`, `src/state_progress.rs:452–499,423–435`, `src/views/dialogs.rs:71–87`. An explicit chapter request retains its `at` offset when Stay is chosen; the label promises the device’s saved position, but playback seeks to the chapter instead. Define precedence and display or apply the exact selected destination.

- **S16 · Source review (static; runtime effect unverified).** `src/state_progress.rs:41–43,64–66,362–370`, `src/views/dialogs.rs:36–87`. Matching seconds with opposite finished flags still triggers a conflict, but both buttons show the same time and neither explains the mark. Include completion state in the prompt and send the chosen finished state explicitly when needed.

## Resolution

Fence stale refreshes, display device, position and finished state, and separate an explicit chapter jump from conflict resolution. Apply a choice once to the visible book, twin and transport.

## Acceptance · Linux · Android · Web

Return an older catalog after each choice. Test equal times with opposite marks, an explicit chapter request and a merged book. Compare displayed choice, actual clock, restart and server readback.
