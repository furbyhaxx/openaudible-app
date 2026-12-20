---
document:
  type: "backlog-item"
  id: "B-0092"
  title: "Extend sleep controls and distinguish file jumps"
  description: "Audit OA-30, EXTEND, TRACK — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P3"
  scope: ["src/player.rs", "src/player_media.rs", "src/views/car_mode.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0092 · Extend sleep controls and distinguish file jumps

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P3 · feature

## Evidence at 41c0f50

- **OA-30 · Capability review (static; runtime effect unverified).** `src/player.rs:492-522`, `src/views/car_mode.rs:141-200` and `src/player_media.rs:42-59` prompted separate proposals for timer extension, file navigation and external playback. These are comparison ideas, not regressions against a promised feature.

- **EXTEND · Player comparison (static; runtime effect unverified).** Player comparison: `src/player.rs:492-522,636-652` records timer endpoints and pauses at expiry. There is no extension gesture, fade or shake-reset policy.

- **TRACK · Player comparison (static; runtime effect unverified).** Player comparison: `src/player.rs:486-515` and `src/player_media.rs:42-59` use chapter offsets for navigation. A physical file boundary need not be a chapter.

This is an inferred product gap. Check the [mobile client](https://github.com/advplyr/audiobookshelf-app) for the target version before claiming parity. No support for a particular sensor, vehicle or receiver is assumed.

## Resolution

Offer optional fade, extend near expiry and shake reset on supported sensors. Keep explicit extend everywhere. Distinguish previous and next track from chapter skips and preserve user settings.

## Acceptance · Linux · Android · Web

Use chapters spanning two files. Compare chapter and file skips. Extend during fade, expire asleep, then disable motion access. Check volume restoration, no unexpected restart and manual extension with no sensor.
