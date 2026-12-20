---
document:
  type: "backlog-item"
  id: "B-0030"
  title: "Resume a partial replay consistently"
  description: "Audit S28, P30 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/player.rs", "src/state_downloads.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0030 · Resume a partial replay consistently

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P2 · bug

## Evidence at 41c0f50

- **S28 · Source review (static; runtime effect unverified).** `src/state_network.rs:647–654`, `src/player.rs:743–750`. Local preparation unconditionally resets finished books to zero, whereas streamed/downloaded playback resumes a partial replay when no longer near the end. Use the same resume rule for all sources.

- **P30 · Source review (static; runtime effect unverified).** `src/state_network.rs:646–650` resets every `finished` local book, whereas `src/player.rs:743–750` and `src/state_downloads.rs:384–388` reset only near-end positions. Share the same resume policy across all source types.

## Resolution

Use a single resume rule for local, cached and streamed finished books. Reset to zero only at the end unless the user chose an offset.

## Acceptance · Linux · Android

Replay a finished title, switch away mid-track and return before and after restart. Match the streamed cursor and retained finish flag; explicit chapter selection still wins.

**Web control.** Switch between streamed replays; use the same saved offset and completion rule.
