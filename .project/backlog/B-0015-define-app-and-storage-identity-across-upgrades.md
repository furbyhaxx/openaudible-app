---
document:
  type: "backlog-item"
  id: "B-0015"
  title: "Define app and storage identity across upgrades"
  description: "Audit OA-24 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "debt"
  priority: "P2"
  scope: ["Hobel.toml", "src/library_db.rs", "src/player_local.rs", "src/sources.rs", "src/state_storage.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0015 · Define app and storage identity across upgrades

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P2 · debt

## Evidence at 41c0f50

- **OA-24 · Capability review (static; runtime effect unverified).** Package `dev.rune.app_open_audible` (`Hobel.toml:3`) and storage namespace `dev.rune.openaudible` (`src/state_storage.rs:17`, `src/sources.rs:47`, `src/library_db.rs:20`, `src/player_local.rs:37`) differ. This is a migration risk to document, not evidence that either identifier must change.

## Resolution

Document the package, storage and credential namespaces. Keep deployed identifiers unless a tested, reversible migration is necessary. Make all clients use the intended namespace.

## Acceptance · Linux · Android · Web

Upgrade a populated 0.1.15 profile. Verify sources, credentials, index, cached audio and settings remain reachable on native platforms; browser storage stays origin-scoped. Test rollback on a copy.
