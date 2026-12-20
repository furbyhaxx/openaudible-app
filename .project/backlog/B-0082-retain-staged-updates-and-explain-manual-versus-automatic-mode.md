---
document:
  type: "backlog-item"
  id: "B-0082"
  title: "Retain staged updates and explain manual versus automatic mode"
  description: "Audit S32, S33, UI-36 — Updates and documented behavior"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["i18n/app/en.json", "src/state_updater.rs", "src/views/home.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0082 · Retain staged updates and explain manual versus automatic mode

[PLAN-0001 · 11 · Updates and documented behavior](../plans/0001-audit/plan.md#stage-11) · P2 · bug

## Evidence at 41c0f50

- **S32 · Source review (static; runtime effect unverified).** `src/state_updater.rs:70–87,119–147,219–239`, `src/views/settings.rs:261–287`. Manual offline checks or a failed periodic check replace Ready with Error; the staged file still exists but cannot be installed, skipped or applied on close. Keep staged release state separate from the latest check result.

- **S33 · Source review (static; runtime effect unverified).** `src/views/settings.rs:211–216`, `i18n/app/en.json:325,336`, `src/state_updater.rs:219–225`. The message ignores the automatic-update setting, while close-time application requires it. Make the text mode-aware.

- **UI-36 · Source review (static; runtime effect unverified).** `src/views/settings.rs:211-216`; `src/views/home.rs:499-505`; `src/state_updater.rs:219-225`; `i18n/app/en.json:325,336`. Desktop messages promise automatic installation even when Manual mode disables the close handler. Select hints based on mode.

No Android installer flow was tested in the audit.

## Resolution

Separate stage validity from last check status and choose labels by platform and mode. Preserve valid staged data across retries and restart.

## Acceptance · Linux · Android

Stage a test release then fail a later check offline. Verify Update and Skip still work. On isolated Linux copies compare manual and automatic close behavior. On Android only explicit Update may launch installation.

**Web control.** No installer, automatic-update prompt or native staging action is offered.
