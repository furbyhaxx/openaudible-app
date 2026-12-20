---
document:
  type: "backlog-item"
  id: "B-0013"
  title: "Finish refresh exactly once for all eligible sources"
  description: "Audit S18, UI-22, UI-21 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_sources.rs", "src/views/home.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0013 · Finish refresh exactly once for all eligible sources

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P2 · bug

## Evidence at 41c0f50

- **S18 · Source review (static; runtime effect unverified).** `src/state_sources.rs:590–596,604–633,653–661`, `src/views/home.rs:151–153`. With enabled sources lacking sessions, no server completion callback runs and the local-only completion condition is false. With multiple sources the first response instead completes refresh early. Track outstanding jobs and complete every exit path.

- **UI-22 · Source review (static; runtime effect unverified).** `src/state_sources.rs:590-595,604-610,635-662`; `src/views/home.rs:151-153`. The first server completion ends refresh; local-only refresh completes immediately, and an enabled server missing credentials returns without completion. Track outstanding requests including early failures.

- **UI-21 · Source review (static; runtime effect unverified).** `src/views/settings.rs:495-512`; `src/state_sources.rs:413-419,583-589`. Both handlers return without scanning and remove cached source books. Disable these controls while paused or offer Enable and Refresh.

## Resolution

Count enabled operations through success, cancellation and early errors. Disable refresh for paused sources or explicitly enable first. Finish only after the last participating job.

## Acceptance · Linux · Android · Web

Mix slow and fast servers, local-only, no credentials, paused and failed sources. The spinner lasts through the last result, always stops and never silently discards a paused index.
