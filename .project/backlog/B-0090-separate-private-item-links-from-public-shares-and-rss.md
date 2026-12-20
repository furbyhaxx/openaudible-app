---
document:
  type: "backlog-item"
  id: "B-0090"
  title: "Separate private item links from public shares and RSS"
  description: "Audit SHARE — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P3"
  scope: ["src/api.rs", "src/state_library.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0090 · Separate private item links from public shares and RSS

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P3 · feature

## Evidence at 41c0f50

- **SHARE · Comparison table (static; runtime effect unverified).** Comparison table, Share / links: `src/api.rs:349-351` constructs a signed-in item URL; `src/state_library.rs:408-435` shares it or text. Neither creates a public share nor offers RSS playback. [ABS reference](https://audiobookshelf.org/docs/documentation/libraries/common-content/public-shares)

## Resolution

Identify links that require sign-in. Support authorized creation, consumption and revocation of public shares and RSS playback with explicit scope and confirmation.

## Acceptance · Linux · Android · Web

Use a private test server and disposable item. Compare authenticated links versus public access, revoke the test share and check expiry, RSS playback, denied permissions and no account token in links.
