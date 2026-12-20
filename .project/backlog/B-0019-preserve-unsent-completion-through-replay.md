---
document:
  type: "backlog-item"
  id: "B-0019"
  title: "Preserve unsent completion through replay"
  description: "Audit S17 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/api.rs", "src/state_progress.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0019 · Preserve unsent completion through replay

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P1 · bug

## Evidence at 41c0f50

- **S17 · Source review (static; runtime effect unverified).** `src/state_progress.rs:218–225,393–409`, `src/api.rs:320–332`. Replay always replaces `entry.local` but skips updating its pending state. A pending finish saved offline can therefore upload the replay position instead of the completed position, potentially with no explicit finished flag. Separate the pending server snapshot/mark from the local replay cursor.

## Resolution

Keep an immutable pending completion separate from the replay cursor. Retire it only after the matching acknowledgment; respect explicit unfinish and disabling sync.

## Acceptance · Linux · Android · Web

Finish offline, replay to 30 s, restart and reconnect. Server retains completion, replay resumes at 30 s and an old acknowledgment cannot clear a newer intent. Disable sync and verify no pending write escapes.
