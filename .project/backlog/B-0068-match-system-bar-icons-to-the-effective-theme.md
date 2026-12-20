---
document:
  type: "backlog-item"
  id: "B-0068"
  title: "Match system bar icons to the effective theme"
  description: "Audit A2 — Accessibility, themes and languages"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/lib.rs", "src/theme.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0068 · Match system bar icons to the effective theme

[PLAN-0001 · 09 · Accessibility, themes and languages](../plans/0001-audit/plan.md#stage-09) · P1 · bug

## Evidence at 41c0f50

- **A2 · Android run.** App Light + system Dark: white time/battery icons on near-white background — `88-light-theme-profile.png`, crop `88-crop-status.png`; App Dark + system Light: black icons on dark background — `90-dark-syslight.png`, crop `90-crop-status.png`; control (both Light): readable black icons — `89-light-syslight.png`, crop `89-crop-status.png`. Mechanism inferred ([INFERENCE]): the app selects its palette from `s.theme_mode.dark(cx.env().system_dark)` (`src/theme.rs:24`) but never updates the Android status-bar icon appearance (`WindowInsetsController.setAppearanceLightStatusBars`/Hobel equivalent); the window keeps the system uiMode appearance.
  Captures: [88-crop-status](../plans/0001-audit/evidence/88-crop-status.webp), [89-crop-status](../plans/0001-audit/evidence/89-crop-status.webp), [90-crop-status](../plans/0001-audit/evidence/90-crop-status.webp).

## Resolution

Update status and navigation foregrounds with the app’s effective palette on launch, theme changes, resume and rotation.

## Acceptance · Android

Cross system light and dark with app Light, Dark and System, then wallpaper colors. Inspect time, battery and navigation icons on Profile, detail and player. No white on white or dark on dark.

**Linux and web control.** Force the opposite app theme and check header, inset and toolbar readability. No Android chrome overrides.
