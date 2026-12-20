---
document:
  type: "backlog-item"
  id: "B-0043"
  title: "Respect denied focus, interruption and ducking"
  description: "Audit P40, P41, P42 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/player.rs", "src/player_media.rs", "tests/android_playback.sh"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0043 · Respect denied focus, interruption and ducking

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P1 · bug

## Evidence at 41c0f50

- **P40 · Source review (static; runtime effect unverified).** `src/player_media.rs:53–61` changes only the current player’s volume. `src/player.rs:198–206,444–452,701–729` creates replacement players with the configured rate but no duck state. Preserve current focus attenuation across track changes, cache adoption and book switches.

- **P41 · Source review (static; runtime effect unverified).** `src/player_media.rs:42–46` pauses and publishes Paused immediately. Pinned Hobel `session/machine.rs:137–148,256–275,285–300` clears `resume_on_gain` whenever Paused is published, so the normal focus-gain transition no longer produces Play. Distinguish transient interruption from user pause and headphone removal.

- **P42 · Source review (static; runtime effect unverified).** `src/player.rs:367–374` starts audio before publishing Playing; pinned Hobel `HobelMediaService.kt:448–467` requests focus asynchronously and disregards the result. A denied request does not stop playback. Propagate the focus result and gate playback accordingly.

## Resolution

Gate start on focus grant. Preserve transient resume intent and attenuation across replacements; distinguish user pause, permanent loss and route disconnect.

## Acceptance · Android

Deny focus, interrupt then regain it, duck across a track switch and disconnect headphones during interruption. Verify audio output and session state; never resume after manual pause or unplug.

**Linux and web control.** Interrupt playback and resume via the platform controls. Check that Android-specific focus handlers are absent and manual pause is retained.
