---
document:
  type: "backlog-item"
  id: "B-0080"
  title: "Measure actual listening time, streaks and sessions"
  description: "Audit S29, UI-10, D-07, OA-20 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["i18n/app/en.json", "src/state.rs", "src/state_network.rs", "src/views/library_listen.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0080 · Measure actual listening time, streaks and sessions

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · feature

## Evidence at 41c0f50

- **S29 · Source review (static; runtime effect unverified).** `src/state.rs:631-642,768-785`, `src/state_network.rs:271-295,443-460,561-568` and `src/views/library_listen.rs:52-92`: streak only moves from zero to one, resumes increment sessions but some fresh plays do not, and elapsed time is capped at five seconds per poll.

- **UI-10 · Source review (static; runtime effect unverified).** `src/state.rs:631-642,768-786`; `src/state_network.rs:266-279,556-568`; `src/views/library_listen.rs:45-96`. Streak only changes from zero to one; there is no date tracking. Sessions increment through resume but not ordinary book-start paths. Track calendar days and consistently defined listening sessions.

- **D-07 · Linux run.** Signed-in live session showed Profile "0 day streak · 0h 0m listened · 1 finished" (`phone-111-profile-top.png`) and Library › Listen "0 days in a row / 0m listened across 0 sessions" (`phone-10-library.png`) while the server had 3 in-progress books and 1 finished. Stats only come from local counters seeded/updated in-app (`src/state.rs:426-433, 635-637, 775-780`; `src/views/library_listen.rs:45-95`; `src/views/settings.rs:119-134`). Demo mode's 14 h stats are seeded (`src/state.rs:426-433`), so the numbers differ completely between demo and real library.
  Additional evidence: [phone-10-library](../plans/0001-audit/evidence/phone-10-library.webp).

- **OA-20 · Capability review (static; runtime effect unverified).** `src/state.rs:631-638,768-781` increments on resume, counts playback time in capped poll intervals and has no calendar calculation. Demo starts with 842 minutes, 14 days and 29 sessions (`src/state.rs:426-432`). The Profile string at `i18n/app/en.json:338` has no day-count plural and there is no server history import.

## Resolution

Store dated listening intervals and distinct session starts. Reconcile server history without double counting or label device-only totals explicitly. Keep demo stats isolated.

## Acceptance · Linux · Android · Web

Cross midnight and a missed day with a controlled clock. Pause, resume, start a new title and play at 2× in background. Compare elapsed listening versus media progress, server history and restart without duplicate time.
