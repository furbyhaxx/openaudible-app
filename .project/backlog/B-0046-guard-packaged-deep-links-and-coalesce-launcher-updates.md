---
document:
  type: "backlog-item"
  id: "B-0046"
  title: "Guard packaged deep links and coalesce launcher updates"
  description: "Audit A22, OA-23 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P3"
  scope: ["AndroidManifest.xml", "Hobel.toml", "src/state_shortcuts.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0046 · Guard packaged deep links and coalesce launcher updates

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P3 · bug

## Evidence at 41c0f50

- **A22 · Android run.** Logcat on cold start reported `open-audible: launcher shortcuts: Superseded`, followed by successful publication. `src/state_shortcuts.rs:129-133` logs publication errors.
  Additional evidence: [68-cold-deeplink](../plans/0001-audit/evidence/68-cold-deeplink.webp).

- **OA-23 · Disproved on Android debug.** The source manifest alone raised a registration question (`AndroidManifest.xml:34-37`, `Hobel.toml:6`). Android debug QA disproved a missing-handler bug: both warm and cold play links and three dynamic shortcuts worked (`24-deep-link.png`, `68-cold-deeplink.png`, `32-launcher-shortcuts.png`). Keep this as a package regression check.
  Additional evidence: [24-deep-link](../plans/0001-audit/evidence/24-deep-link.webp), [32-launcher-shortcuts](../plans/0001-audit/evidence/32-launcher-shortcuts.webp), [68-cold-deeplink](../plans/0001-audit/evidence/68-cold-deeplink.webp).

## Resolution

Keep the builder-generated intent registration. Treat superseded shortcut publishes separately from real errors. Check installed debug and release artifacts before changing the manifest.

## Acceptance · Android

Launch from a shortcut, warm and cold links and an invalid ID. Inspect merged intent filters, target book and logs. Rapid publishes end with the latest three eligible links or fewer; real failures remain visible.

**Linux and web control.** Open the same book via the library, check normal resumption and invalid item handling. No Android launcher controls.
