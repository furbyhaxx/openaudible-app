---
document:
  type: "backlog-item"
  id: "B-0064"
  title: "Make chapter navigation and sleep options truthful"
  description: "Audit UI-26, UI-27, P44, UI-41, A14 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/model.rs", "src/player.rs", "src/views/now_playing.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0064 · Make chapter navigation and sleep options truthful

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · bug

## Evidence at 41c0f50

- **UI-26 · Source review (static; runtime effect unverified).** `src/views/now_playing.rs:407-447`; `src/player.rs:486-490,504-515`; `src/views/player_panels.rs:578-597`. Next on the final chapter and both controls without chapters silently do nothing; End of Chapter without chapters actually sets book-end. Disable or hide unavailable actions.

- **UI-27 · Source review (static; runtime effect unverified).** `src/views/player_panels.rs:563-568,636-648`. Display clamps to the current book, but decrement mutates the previous, potentially much larger count. Clamp stored count first and disable bound controls.

- **P44 · Source review (static; runtime effect unverified).** `src/player.rs:151–159` defines `sleep_timer_remaining`; `src/views/now_playing.rs:449–450` and `src/views/player_panels.rs:423–442` display the original selection only. Bind the existing remaining-time calculation to the player.

- **UI-41 · Source review (static; runtime effect unverified).** `src/player.rs:151-160`; `src/views/now_playing.rs:449-450`; `src/model.rs:329-335`. The timer chip reports the originally selected duration even just before expiry. Display remaining time while active.

- **A14 · Android run.** `26-sleep-timer.png` and `80-de-sleep-empty-chapters.png`: the apply button for “Stop after chapters” visually reads “Done”/“Fertig” (same as the sheet’s top-right close button) while its a11y label is “End of 2 chapters”; the “1 hr”/“1 Std.” chip is clipped at the right edge and “1 hr 30 min” is off-screen (`[0,0]`).
  Captures: [26-sleep-timer](../plans/0001-audit/evidence/26-sleep-timer.webp).

## Resolution

Disable impossible chapter actions, distinguish book end, clamp stored count on book change and show the actual remaining time. Name the apply action by its effect and reveal all presets.

## Acceptance · Linux · Android · Web

Switch from 30 chapters to two to none. Test final chapter, decrement once, 90-minute preset, custom clock expiry and cancel. Compare displayed countdown and actual stop; no inert enabled control or ambiguous Done.
