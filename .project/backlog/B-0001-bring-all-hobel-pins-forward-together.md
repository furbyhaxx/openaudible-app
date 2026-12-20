---
document:
  type: "backlog-item"
  id: "B-0001"
  title: "Bring all Hobel pins forward together"
  description: "Audit DEP — Build and immediate playback blockers"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "chore"
  priority: "P2"
  scope: ["Cargo.lock", "Cargo.toml"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0001 · Bring all Hobel pins forward together

[PLAN-0001 · 00 · Build and immediate playback blockers](../plans/0001-audit/plan.md#stage-00) · P2 · chore

## Evidence at 41c0f50

- **DEP · Dependency check.** `Cargo.toml:10-41`, `Cargo.lock` pin `1a81f6e7e775`. The owned dependency check and ancestry check found one descendant, `4be707e052a92f92f79764c21830aaae694d24d7` (Hobel 0.0.21). Upstream CHANGELOG and example manifests show a PsychoScript update and version bumps. OpenAudible already resolves idna_adapter 1.2.2 and does not resolve hobel-psychoscript. No new app feature was identified.

## Resolution

Recheck upstream dev and ancestry. In a separate commit change direct, build and patch pins and the lockfile together. Inspect any newer range before adopting it.

## Acceptance · Linux · Android · Web

Run the pin check and the focused library and UI tests. Compare all three builds against the audit baseline; record the separate web failure until repaired. No mixed Hobel revisions.
