---
document:
  type: "backlog-item"
  id: "B-0029"
  title: "Handle unknown durations and fractional chapter boundaries"
  description: "Audit P15, P45 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/local/probe.rs", "src/local/scan.rs", "src/player.rs", "src/player_local.rs", "src/player_media.rs", "src/views/now_playing.rs", "src/views/player_controls.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0029 · Handle unknown durations and fractional chapter boundaries

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **P15 · Source review (static; runtime effect unverified).** `src/local/probe.rs:105–121` permits zero duration; `src/local/scan.rs:591–634` then assigns equal offsets to consecutive tracks, and `src/player_local.rs:6–10` selects the last such track. At zero total duration, `src/player_media.rs:28–30` clamps playback time to zero and `src/player.rs:633–656` cannot finish the book or advance the queue. Recover actual duration from the backend and advance by track index rather than ambiguous timestamps.

- **P45 · Source review (static; runtime effect unverified).** `src/player.rs:168–173` changes the actual chapter end, affecting the seek range at `src/views/player_controls.rs:76–78` and timestamps at `src/views/now_playing.rs:267–269`. Protect division separately without extending media bounds.

## Resolution

Advance by track identity when offsets coincide. Incorporate measured durations and guard zero ranges without changing chapter ends.

## Acceptance · Linux · Android · Web

Play two unknown-length tracks followed by a known one, then a chapter shorter than one second. Verify order, exact seek bounds, one completion and queue advance. Include an all-unknown book.
