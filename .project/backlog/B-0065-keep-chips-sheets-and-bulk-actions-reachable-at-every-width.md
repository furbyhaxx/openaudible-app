---
document:
  type: "backlog-item"
  id: "B-0065"
  title: "Keep chips, sheets and bulk actions reachable at every width"
  description: "Audit D-13, D-14, A12, UI-29 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/dialogs.rs", "src/views/library_books.rs", "src/views/now_playing.rs", "src/views/onboarding.rs", "src/views/onboarding_parts.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0065 · Keep chips, sheets and bulk actions reachable at every width

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · bug

## Evidence at 41c0f50

- **D-13 · Linux run.** At 1280x800 Speed/Sleep sheets span ~984 px (`laptop-20-timer-click.png`, `laptop-21-timer-lower.png`), custom-timer stepper and "Set 20 min" stretched full width; on 390 the sleep preset row clips "45 min/+60" with no scroll hint and "Stop after chap…" is truncated (`phone-50-timer.png`, `phone-146-demo-timer-panel.png`); sort dialog last row clipped (`phone-13-filter.png`). Code: `src/views/player_panels.rs:49-201, 423-490`, `src/views/dialogs.rs:106-170`.
  Captures: [laptop-21-timer-lower](../plans/0001-audit/evidence/laptop-21-timer-lower.webp).

- **D-14 · Linux run.** Library filter chips: "Finishe…" cut at right (`phone-11-audiobooks.png`, `phone-15-unplayed.png`, `resize-390-local-lib.png`); Now Playing chips: "Up Next" rendered as "Up" (`phone-116-demo-nowplaying.png`, `resize-390-player.png`); `src/views/library_books.rs:22-70`, `src/views/now_playing.rs:229-...` (`scroll_x` rows with no edge fade/indicator).
  Captures: [phone-11-audiobooks](../plans/0001-audit/evidence/phone-11-audiobooks.webp).

- **A12 · Android run.** `24-deep-link.png`, `99-predictive-back-preview.png` (“Up Ne…” cut at right in English); `76-de-player.png` (“Nächste Titel” cut to a sliver in German); “Chapters” is icon-only while “Clips & Notes”, “Book details”, “Up Next” have text, and there is no fade/scroll affordance.
  Captures: [76-de-player](../plans/0001-audit/evidence/76-de-player.webp).

- **UI-29 · Source review (static; runtime effect unverified).** `src/views/library_books.rs:141-184,292-337,348-387`; `src/views/onboarding.rs:434-451`; `src/views/onboarding_parts.rs:289-309`. At 320 points, bulk buttons have about 49 points each for text after gaps, padding and icon; Ready offers two long actions side by side. Stack/wrap actions or provide compact labels, especially in German.

## Resolution

Constrain wide dialogs, allow vertical scroll, and wrap or indicate sideways content. Give Chapters a consistent label. Stack bulky Ready and selection actions at narrow widths.

## Acceptance · Linux · Android · Web

At 320 and 390 wide reach Finished, Up Next, all sleep presets and the last Narrator row. Test Ready and bulk selection in German at large text. At desktop widths inspect centering and keyboard reachability.
