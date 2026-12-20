---
document:
  type: "backlog-item"
  id: "B-0093"
  title: "Evaluate and implement receiver and automotive playback"
  description: "Audit CAST — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P3"
  scope: ["AndroidManifest.xml", "src/player_media.rs", "src/state_library.rs", "src/views/car_mode.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0093 · Evaluate and implement receiver and automotive playback

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P3 · feature

## Evidence at 41c0f50

- **CAST · Player comparison (static; runtime effect unverified).** Player comparison: `src/state_library.rs:296-337` selects audio routes, and `src/views/car_mode.rs:141-200` is an in-app control surface. Neither establishes receiver playback or an automotive media browser.

This is an inferred product gap. Check the [mobile client](https://github.com/advplyr/audiobookshelf-app) for the target version before claiming parity. No support for a particular sensor, vehicle or receiver is assumed.

## Resolution

Separate device output from casting. Plan receiver discovery, authorized handoff, remote controls and position reconciliation. Expose Android Auto browsing and transport separately from car mode. Evaluate CarPlay against the absence of an iOS target before scheduling a new platform.

## Acceptance · Linux · Android · Web

Exercise a real receiver, network loss and local return, then Android Auto simulator and stationary hardware. Check title, controls, one active session and position. Document unsupported environments; no inert menu or claim of CarPlay support without a verified iOS host.
