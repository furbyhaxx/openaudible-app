---
document:
  type: "backlog-item"
  id: "B-0063"
  title: "Add the missing car controls and text"
  description: "Audit D-12, A20 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["src/views/car_mode.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0063 · Add the missing car controls and text

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · feature

## Evidence at 41c0f50

- **D-12 · Linux run.** `src/views/car_mode.rs:141-200` bottom row only has rewind-15 and bookmark (no forward skip, unlike main player's ±15/30 rings). Cover-only identity: `phone-140-carmode-active.png`, `laptop-26-carwide.png`. Also no visible bookmark feedback (D-05).
  Additional evidence: [phone-140-carmode-active](../plans/0001-audit/evidence/phone-140-carmode-active.webp).

- **A20 · Android run.** `86-de-car-mode-main.png`: large cover, pause, remaining time, progress bar, skip-back 15 and “add clip” only; book name is readable only inside the small cover art.
  Captures: [86-de-car-mode-main](../plans/0001-audit/evidence/86-de-car-mode-main.webp).

## Resolution

Provide a large current title, chapter, forward and back skips, play and clip feedback. Retain the safety notice and avoid dense controls.

## Acceptance · Linux · Android · Web

While stationary, enter car mode in both orientations, use every action without cover art and exit. Confirm skip direction and duration, one saved bookmark and unchanged playback position on exit.
