---
document:
  type: "backlog-item"
  id: "B-0007"
  title: "Separate sign-out from permanent source removal"
  description: "Audit UI-07, D-03 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_progress.rs", "src/state_sources.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0007 · Separate sign-out from permanent source removal

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · bug

## Evidence at 41c0f50

- **UI-07 · Source review (static; runtime effect unverified).** `src/views/settings.rs:513-520`; `src/state_sources.rs:695-720`; `src/state_progress.rs:118-134`. A single tap clears credentials and all saved source positions, including pending offline changes, without confirmation. Warn about pending changes and require confirmation.

- **D-03 · Linux run.** Sign-out absent from code (`grep sign_out|logout` finds none; Profile only has `remove_source` in `src/views/settings.rs:504-528`, `src/state_sources.rs:695-721`). Profile card: Pause / Refresh / Remove (`phone-76-profile.png`, `phone-111-profile-top.png`). One click on Remove immediately dropped to onboarding with toast "Removed "localhost"" (`phone-112-remove-confirm.png`), no confirmation dialog.
  Additional evidence: [phone-76-profile](../plans/0001-audit/evidence/phone-76-profile.webp), [phone-112-remove-confirm](../plans/0001-audit/evidence/phone-112-remove-confirm.webp).

## Resolution

Add explicit sign-out, preserving the source and protected unsent work for that identity. Confirm removal with the pending count, retained data consequences and a cancel path. Never silently discard unsent progress.

## Acceptance · Linux · Android · Web

Queue a position offline. Cancel removal and restart; it must remain. Sign out and back in as the same account and verify one upload. Explicitly confirm removal on another fixture and verify only that source disappears.
