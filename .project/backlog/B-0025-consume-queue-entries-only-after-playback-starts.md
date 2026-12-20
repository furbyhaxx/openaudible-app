---
document:
  type: "backlog-item"
  id: "B-0025"
  title: "Consume queue entries only after playback starts"
  description: "Audit S24, P28, UI-09 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state.rs", "src/state_library.rs", "src/state_network.rs", "src/views/player_queue.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0025 · Consume queue entries only after playback starts

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **S24 · Source review (static; runtime effect unverified).** `src/state_library.rs:89–98`, `src/state.rs:792–796`, `src/views/player_queue.rs:212–214`. Missing/disabled books are removed as the queue is searched, and the next item is removed before authentication, conflict selection, network or media startup succeeds. Preserve unavailable entries and consume only after successful activation.

- **P28 · Source review (static; runtime effect unverified).** `src/state_library.rs:89–97` removes and persists the next entry before `src/state.rs:792–796` attempts playback and announces success. Offline errors, failed opens or dismissed conflict prompts lose the item and halt progression. Consume the queue only on successful activation.

- **UI-09 · Source review (static; runtime effect unverified).** `src/views/player_queue.rs:211-215`; `src/state.rs:792-795`; `src/state_library.rs:89-97`; `src/state_network.rs:527-541`. Manual selection and automatic advance consume the item before checking connectivity, credentials, resume choice or successful playback. Commit removal after playback succeeds; retain failed items.

## Resolution

Keep an entry reserved until its selected book actually opens. Retain unavailable entries with retry or skip. Persist success once and suppress premature announcements.

## Acceptance · Linux · Android · Web

Try manual and automatic advance with a disabled source, offline failure, conflict dismissal and late media error. Restart and retry: the item remains until it plays and the next item stays ordered.
