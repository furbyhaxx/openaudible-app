---
document:
  type: "backlog-item"
  id: "B-0010"
  title: "Cancel pending onboarding when leaving the wizard"
  description: "Audit S11, UI-03 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_onboarding.rs", "src/views/onboarding.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0010 · Cancel pending onboarding when leaving the wizard

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · bug

## Evidence at 41c0f50

- **S11 · Source review (static; runtime effect unverified).** `src/views/onboarding.rs:200,277`, `src/state_onboarding.rs:175–208,321–337,509–543`. Back clears busy state but does not advance the attempt counter. A delayed successful login or quick scan still installs the source, persists credentials and changes the wizard after the user left. Invalidate pending attempts on cancel, close and replacement.

- **UI-03 · Source review (static; runtime effect unverified).** `src/state_onboarding.rs:183-208,303-337,509-547`. Back clears busy but does not invalidate the attempt. A late response can add a source, move the wizard to Ready, or close another screen. Invalidate attempts on cancellation and wizard transitions.

## Resolution

Invalidate active sign-in and quick-scan attempts on Back, close and replacement. Release provisional folder handles; persist only a current accepted result.

## Acceptance · Linux · Android · Web

Pause login or folder enumeration, go Back, start a different source, then finish the first request. Only the second may change Ready, credentials, navigation or storage.
