---
document:
  type: "backlog-item"
  id: "B-0066"
  title: "Keep scrolling content and desktop chrome distinct"
  description: "Audit A11, D-17, D-22 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/detail.rs", "src/views/home.rs", "src/views/library.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0066 · Keep scrolling content and desktop chrome distinct

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · bug

## Evidence at 41c0f50

- **A11 · Android run.** `108-detail-landscape-scrolled.png` — “Description” heading and text draw beneath the back circle button and behind status-bar icons after scrolling; the top bar has no background/clip boundary.
  Captures: [108-detail-landscape-scrolled](../plans/0001-audit/evidence/108-detail-landscape-scrolled.webp).

- **D-17 · Linux run.** `phone-09-home.png`, `laptop-02-home.png`, `crop-laptop-top.png`, `crop-phone09-top.png`; `src/views/home.rs:151-154` wraps Home in `PullToRefresh`. A stray gray dash appeared below the Home header at rest even without a pull gesture.
  Captures: [crop-laptop-top](../plans/0001-audit/evidence/crop-laptop-top.webp).

- **D-22 · Linux run.** Observed on Library laptop Audiobooks hover (`laptop-04-audiobooks.png`, `laptop-05-cards.png`): grey rectangle behind tab text, no rounding, inconsistent with pill hover used elsewhere. Low polish.
  Additional evidence: [laptop-04-audiobooks](../plans/0001-audit/evidence/laptop-04-audiobooks.webp).

## Resolution

Reserve safe space or a solid top bar for detail actions. Hide the refresh indicator at rest and align desktop tab hover styling with neighboring controls.

## Acceptance · Linux · Android · Web

Rotate, scroll Description under the top edge then return Home. No text collides with system or floating buttons, no idle dash. Hover each library tab, keyboard-focus it and pull to refresh on touch.
