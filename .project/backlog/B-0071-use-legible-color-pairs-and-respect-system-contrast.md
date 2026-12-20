---
document:
  type: "backlog-item"
  id: "B-0071"
  title: "Use legible color pairs and respect system contrast"
  description: "Audit UI-30, UI-46 — Accessibility, themes and languages"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["CHANGELOG.md", "src/theme.rs", "src/views/dialogs.rs", "src/views/mini_player.rs", "src/views/now_playing.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0071 · Use legible color pairs and respect system contrast

[PLAN-0001 · 09 · Accessibility, themes and languages](../plans/0001-audit/plan.md#stage-09) · P2 · bug

## Evidence at 41c0f50

- **UI-30 · Source review (static; runtime effect unverified).** `src/theme.rs:55-59,70-80`, `src/views/dialogs.rs:433-441` and `src/views/player_panels.rs:452-479`: white against #E07B00 is about 3:1, below 4.5:1 for normal text. Measure resolved placeholder pairs as well.

- **UI-46 · Source review (static; runtime effect unverified).** `src/theme.rs:23-33,266-302`; `src/views/now_playing.rs:555-558,681`; `src/views/mini_player.rs:328`; `CHANGELOG.md:48`. Cover-derived gradients and fixed snackbar colors bypass system colors, while reduced transparency is explicitly discarded. Use semantic system-color fallbacks when accessibility preferences are active.

## Resolution

Choose contrast-tested text and placeholder colors. Apply high-contrast and reduced-transparency preferences to art gradients, translucent surfaces and snackbars.

## Acceptance · Linux · Android · Web

Measure actual light, dark and high-contrast pairs on raised surfaces with bright and dark art. Normal text reaches 4.5:1, large text and essential graphical controls 3:1. Check opaque alternatives and wallpaper palette.
