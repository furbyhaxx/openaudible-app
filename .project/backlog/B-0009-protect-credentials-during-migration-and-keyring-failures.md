---
document:
  type: "backlog-item"
  id: "B-0009"
  title: "Protect credentials during migration and keyring failures"
  description: "Audit S36, D-20 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_storage.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0009 · Protect credentials during migration and keyring failures

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · bug

## Evidence at 41c0f50

- **S36 · Source review (static; runtime effect unverified).** `src/state_storage.rs:161–181,435–453`. Legacy deletion and configuration persistence proceed regardless of replacement write success; ordinary credential writes/deletes are asynchronous and unordered. Verify the replacement before deletion and serialize credential changes by source.

- **D-20 · Linux run.** Without Secret Service, the desktop log reported `org.freedesktop.DBus.Error.ServiceUnknown: The name is not activatable` while saving the credential. No user warning appeared. `src/state_storage.rs:432-453` logs storage failure. The README already qualifies credential persistence.

## Resolution

Serialize saves and deletes per source. Verify the replacement before removing the old secret. Show a session-only warning if persistence is unavailable; never fall back to plaintext.

## Acceptance · Linux · Android

Fault the write, restart, recover the old login and retry migration. Race save with removal. Successful migration retains exactly the intended credential. On a host without Secret Service the warning survives navigation.

**Web control.** Reload without native credentials. Require an explicit reconnect, never plaintext token persistence.
