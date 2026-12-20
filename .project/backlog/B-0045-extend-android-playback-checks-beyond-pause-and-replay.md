---
document:
  type: "backlog-item"
  id: "B-0045"
  title: "Extend Android playback checks beyond pause and replay"
  description: "Audit P49 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "chore"
  priority: "P2"
  scope: ["tests/android_playback.sh"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0045 · Extend Android playback checks beyond pause and replay

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P2 · chore

## Evidence at 41c0f50

- **P49 · Source review (static; runtime effect unverified).** `tests/android_playback.sh:36-59` exercises sleep, final stop with --track-end, pause, play and a synthetic noisy event. It does not verify a transition between two tracks, relative seeks or audio focus. This is a coverage gap.

`README.md:11` promises locked pause, resume and track advance plus automatic pause on wired, Bluetooth and speaker disconnect. Actual keyguard, physical routes and multi-track transitions remain unverified.

## Resolution

Extend the existing emulator script with distinct short tracks, precise relative seeks, timer and focus scenarios. Pair it with a physical route and lock-screen check.

## Acceptance · Android

Verify two different tracks advance asleep, final stop and replay, noisy event, manual pause versus focus regain and both skip directions. Check media and output state together. Repeat on hardware with Bluetooth and wired audio.

**Linux and web control.** Play the same short two-track fixture and verify order, skip and final stop through the actual controls. No Android bridge required.
