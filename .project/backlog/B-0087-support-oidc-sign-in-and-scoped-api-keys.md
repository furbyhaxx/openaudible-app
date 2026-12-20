---
document:
  type: "backlog-item"
  id: "B-0087"
  title: "Support OIDC sign-in and scoped API keys"
  description: "Audit OA-16 — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["src/api.rs", "src/views/onboarding.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0087 · Support OIDC sign-in and scoped API keys

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P2 · feature

## Evidence at 41c0f50

- **OA-16 · Capability review (static; runtime effect unverified).** Only username/password login (`src/api.rs:175-191`; `src/views/onboarding.rs:289-337`). No OIDC redirect flow, no API key input. [ABS reference](https://www.audiobookshelf.org/guides/oidc_authentication) [API keys](https://audiobookshelf.org/docs/documentation/server-management/api-keys)

## Resolution

Discover supported login methods. Use the system browser and verified return flow for OIDC. Keep key entry separate from passwords and restrict credentials to their origin. Check server user-context support before enabling an action.

## Acceptance · Linux · Android · Web

Exercise successful, cancelled and expired login, wrong return context, revoked key, insufficient scope and reconnect. Confirm account boundaries, no secrets in UI history or diagnostics and normal password login still works.
