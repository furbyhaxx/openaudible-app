---
document:
  type: "backlog-item"
  id: "B-0008"
  title: "Reconnect an existing account without starting over"
  description: "Audit S04, UI-23, OA-15 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P1"
  scope: ["src/state_network.rs", "src/state_onboarding.rs", "src/state_sources.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0008 · Reconnect an existing account without starting over

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · feature

## Evidence at 41c0f50

- **S04 · Source review (static; runtime effect unverified).** `src/state_network.rs:72–81`, `src/state_sources.rs:590–595`, `src/views/settings.rs:315–334,479–520`, `src/state_onboarding.rs:524–533`. Web reload or unavailable native credential storage leaves a configured but unusable source. Refresh says to sign in again; adding a server always creates another source, while removing the original deletes queued positions. Provide reauthentication against the existing source and resume its pending work.

- **UI-23 · Source review (static; runtime effect unverified).** `src/state_sources.rs:590-595,745-756`; `src/views/settings.rs:474-520`. An expired source asks users to sign in again but only offers pause, refresh and remove. Add Server creates a new source rather than reauthenticating the existing ID. Provide reconnect/edit.

- **OA-15 · Capability review (static; runtime effect unverified).** Refresh can ask for sign-in (`src/state_sources.rs:590-595,616-622`), but the row offers Pause, Refresh and Remove (`src/views/settings.rs:479-520`). Removing forgets positions (`src/state_sources.rs:704`). Adding uses a fresh allocation attempt at `src/state_sources.rs:745`, which may reuse a previous ID rather than restoring a verified account.

## Resolution

Offer Sign in again and edit connection from the source row. Validate the returning identity before linking data; preserve the source and selected library. Present changed identities as new accounts.

## Acceptance · Linux · Android · Web

Expire authorization during an offline save. Try a wrong password then reconnect. Exactly one source remains, previous references resolve and only its outstanding work retries. Include browser reload and missing keyring.
