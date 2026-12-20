---
document:
  type: "backlog-item"
  id: "B-0051"
  title: "Remap playback and bookmarks when a scan drops tracks"
  description: "Audit P37 — Local ingestion and metadata"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/playable.rs", "src/state_network.rs", "src/state_sources.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0051 · Remap playback and bookmarks when a scan drops tracks

[PLAN-0001 · 06 · Local ingestion and metadata](../plans/0001-audit/plan.md#stage-06) · P2 · bug

## Evidence at 41c0f50

- **P37 · Source review (static; runtime effect unverified).** `src/playable.rs:151–177` shortens the timeline, but `src/state_sources.rs:91–96,299–306` merely clamps the saved position. `map_position` is used only for immediate player failure at `src/state_network.rs:333–341`. Remap saved positions and chapter-associated bookmarks when projecting a changed track list.

## Resolution

Translate saved positions and marks through surviving track IDs and offsets. Define a visible recovery point for marks inside removed tracks.

## Acceptance · Linux · Android

Save marks before, inside and after a bad middle track. Remove it, rescan twice and restart. Surviving marks and playhead address the same content, missing content is explained and offsets never shift twice.

**Web control.** Refresh an equivalent changed server timeline. Never seek beyond duration or silently delete notes.
