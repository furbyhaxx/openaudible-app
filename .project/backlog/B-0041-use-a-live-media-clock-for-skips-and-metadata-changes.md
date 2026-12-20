---
document:
  type: "backlog-item"
  id: "B-0041"
  title: "Use a live media clock for skips and metadata changes"
  description: "Audit P04, P39 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/player.rs", "src/player_media.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0041 · Use a live media clock for skips and metadata changes

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P1 · bug

## Evidence at 41c0f50

- **P04 · Source review (static; runtime effect unverified).** `src/state_network.rs:21–25` explains that frame polls stop while locked; the pinned Hobel `video/player.rs:235–240` explicitly does not wake for progress. `src/player.rs:570–572` dispatches OS actions before refreshing playback time, `src/player_media.rs:48–52` seeks relative to stale state, and `src/player.rs:195–203` uses the same stale position when switching to disk. Sample the live backend clock before either operation.

- **P39 · Source review (static; runtime effect unverified).** `src/player.rs:658–668` republishes metadata at chapter changes but not the current playback position. Pinned Hobel `HobelMediaService.kt:101–136,402–425` rebuilds `PlaybackState` using the last published position whenever metadata changes. Publish current time alongside chapter and artwork updates.

## Resolution

Sample the backend before relative seek, disk handoff and chapter changes. Publish fresh position with metadata and artwork.

## Acceptance · Linux · Android

Let the screen sleep for a minute without frame ticks. Skip both ways, cross a chapter and complete cache adoption. Compare actual audio time with the session clock within one second; no rewind.

**Web control.** Seek immediately after restoring a background tab and verify the displayed and audible time agree.
