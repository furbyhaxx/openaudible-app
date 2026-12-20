---
document:
  type: "backlog-item"
  id: "B-0044"
  title: "Identify the book in media controls and restore artwork"
  description: "Audit P38, A3, A9 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/player.rs", "src/player_media.rs", "src/state_covers.rs", "src/state_downloads.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0044 · Identify the book in media controls and restore artwork

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P2 · bug

## Evidence at 41c0f50

- **P38 · Source review (static; runtime effect unverified).** `src/player.rs:297–303` resets artwork. Downloaded playback never attaches already cached artwork (`src/state_downloads.rs:392–395`), and local playback calls `store_cover` (`src/state_network.rs:455–459`), which returns before `set_artwork` on cache hits (`src/state_covers.rs:230–238`). Attach known artwork consistently after every activation.

- **A3 · Android run.** A/B with the same book: streamed playback notification shows cover — `100-notif-crop.png`; cached playback after restart shows blank artwork — `102-cached-notif-crop.png`. `play_downloaded` (`src/state_downloads.rs:360-402`) calls `player.play_local_book` and returns without `attach_cached_artwork`, unlike `play_local` (`src/state_network.rs:458`) and streaming `play_server` (`src/state_network.rs:566`). `store_cover` (`src/state_covers.rs:230-238`) only calls `set_artwork` when the cover is newly cached; if the cover is already in memory, `set_artwork` is skipped.
  Captures: [100-notif-crop](../plans/0001-audit/evidence/100-notif-crop.webp), [102-cached-notif-crop](../plans/0001-audit/evidence/102-cached-notif-crop.webp).

- **A9 · Android run.** The notification shade showed “Kapitel 1” and “Markus Dittrich”, not the book title (`22b-crop-media.png`). `src/player_media.rs:81-87` assigns the book to album. Verify secure lock-screen rendering separately.
  Additional evidence: [22b-crop-media](../plans/0001-audit/evidence/22b-crop-media.webp).

## Resolution

Publish title, author and chapter in visible media fields. Attach artwork after activation regardless of cache hit and ignore late art from the previous book.

## Acceptance · Linux · Android

Compare the same item streamed, local and cached after restart, then rapidly switch books. Inspect Android shade, secure lock screen and supported desktop media controls. Title remains identifiable and artwork belongs to the active item.

**Web control.** Verify the active title and cover after tab restore, including browser media controls where exposed.
