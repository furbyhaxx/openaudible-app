---
document:
  type: "backlog-item"
  id: "B-0061"
  title: "Keep feedback above the right layer without moving content"
  description: "Audit D-05, A19, A17, D-08 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_library.rs", "src/views/mod.rs", "src/views/player_panels.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0061 · Keep feedback above the right layer without moving content

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · bug

## Evidence at 41c0f50

- **D-05 · Linux run.** `src/views/mod.rs:44-48` mounts `ToastRegion` before `now_playing::mount` (`:148`); `src/views/player_panels.rs:281-290` and `src/state_library.rs:389-393`. Share on detail shows "Book information copied" (`phone-74-detail-share.png`); Share Audiobook in Now Playing overflow closes the sheet with no toast (`phone-68-share-result.png`, `phone-70-share-immediate.png`, `phone-71-share-after.png`); Sync Progress Now from overflow shows nothing (`phone-152-player-toast-test.png`); car-mode bookmark saves "Clip at 2:05:30" (visible later in clips list) with no feedback (`phone-142-carmode-bookmark.png`, `phone-144-clips-after-car.png`).
  Additional evidence: [phone-74-detail-share](../plans/0001-audit/evidence/phone-74-detail-share.webp), [phone-152-player-toast-test](../plans/0001-audit/evidence/phone-152-player-toast-test.webp).

- **A19 · Android run.** `94-save-clip.png` shows a saved-clip toast over the mini-player and bottom navigation area. Check tap interception and actual display time separately; the player-specific snackbar has its own timeout.
  Captures: [94-save-clip](../plans/0001-audit/evidence/94-save-clip.webp).

- **A17 · Android run.** `46-book-menu.png`, `46-crop-miniplayer.png` — a white half-circle of the mini-player pause button is visible in the 42 px margin outside the sheet’s right edge.
  Captures: [46-crop-miniplayer](../plans/0001-audit/evidence/46-crop-miniplayer.webp).

- **D-08 · Linux run.** Scroll to App Updates and check for updates (`phone-79-profile-mid.png` → `phone-80-update-checking.png` → `phone-81-update-result.png`). Profile jumped to the top. Clear cache did the same; theme and language changes retained scroll. Tree identity is a hypothesis, not a measured cause.
  Additional evidence: [phone-79-profile-mid](../plans/0001-audit/evidence/phone-79-profile-mid.webp), [phone-81-update-result](../plans/0001-audit/evidence/phone-81-update-result.webp).

## Resolution

Anchor notifications above player and navigation. Make sheets opaque to covered controls and preserve the keyed Profile viewport. Expose action feedback to assistive tech.

## Acceptance · Linux · Android · Web

Use Share, Sync now and car bookmark. Save a clip and open Book Options. Scroll Profile then check updates and clear cache. Feedback is visible, controls remain usable, no stray pause button and scroll anchor stays put.
