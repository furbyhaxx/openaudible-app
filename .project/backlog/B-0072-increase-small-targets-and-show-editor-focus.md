---
document:
  type: "backlog-item"
  id: "B-0072"
  title: "Increase small targets and show editor focus"
  description: "Audit UI-32, UI-47 — Accessibility, themes and languages"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/dialogs.rs", "src/views/mini_player.rs", "src/views/onboarding_parts.rs", "src/views/player_panels.rs", "src/views/search.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0072 · Increase small targets and show editor focus

[PLAN-0001 · 09 · Accessibility, themes and languages](../plans/0001-audit/plan.md#stage-09) · P2 · bug

## Evidence at 41c0f50

- **UI-32 · Source review (static; runtime effect unverified).** `src/views/player_panels.rs:447-448,655,736-751,777-782`; `src/views/mini_player.rs:195`. Sleep steppers are 32×32, chapter confirmation 36 high, presets and wide mini-player play 40 high. Use 44-point hit targets or outsets.

- **UI-47 · Source review (static; runtime effect unverified).** `src/views/onboarding_parts.rs:248-250`; `src/views/search.rs:65-67`; `src/views/dialogs.rs:398-418`; `src/views/player_panels.rs:889-917`. Search and onboarding add focused outlines; list and clip editors do not. Reuse a consistent focus-visible input helper.

## Resolution

Use hit outsets only where they do not overlap or clip. Align focus indicators in list, clip, search and onboarding fields.

## Acceptance · Linux · Android · Web

Inspect and tap timer steppers, presets, chapter apply and wide mini-player. Verify at least 44×44 logical hit areas, no neighbor activation, visible Tab focus and predictable reverse traversal.
