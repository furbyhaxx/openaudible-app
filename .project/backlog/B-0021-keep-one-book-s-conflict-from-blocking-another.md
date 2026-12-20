---
document:
  type: "backlog-item"
  id: "B-0021"
  title: "Keep one book’s conflict from blocking another"
  description: "Audit S14 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_progress.rs", "src/views/mod.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0021 · Keep one book’s conflict from blocking another

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P2 · bug

## Evidence at 41c0f50

- **S14 · Source review (static; runtime effect unverified).** `src/state_progress.rs:280–294,349–372,443–450`, `src/views/mod.rs:49–51,146–148`. Every conflict monopolizes the global busy flag, including background pending books. While onboarding is open the prompt is not mounted. Dismissing any prompt clears the entire pending play request even if it concerns another book. Separate per-book checks from unrelated uploads and cancel only the matching play intent.

## Resolution

Schedule by account and book. Preserve unrelated play intents, defer hidden prompts until visible, and cancel only the matching request.

## Acceptance · Linux · Android · Web

Queue two books, open onboarding and force a conflict on A. Play B, dismiss A, then reopen. B must play and sync independently; unresolved A remains recoverable.
