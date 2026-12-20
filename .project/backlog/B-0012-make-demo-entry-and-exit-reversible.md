---
document:
  type: "backlog-item"
  id: "B-0012"
  title: "Make demo entry and exit reversible"
  description: "Audit S20, UI-02, D-11, D-23, D-24 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state.rs", "src/state_onboarding.rs", "src/state_sources.rs", "src/state_storage.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0012 · Make demo entry and exit reversible

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · bug

## Evidence at 41c0f50

- **S20 · Source review (static; runtime effect unverified).** `src/state.rs:381–434,853–888`, `src/state_storage.rs:358–367`, `src/state_sources.rs:276–278`, `src/state_onboarding.rs:424–433`. Adding a real source after demo leaves sample queue, favorites, custom lists, listening statistics, loaded demo player and potentially sample bookmarks in real preferences. Use isolated demo state and reset player/collections when leaving it.

- **UI-02 · Source review (static; runtime effect unverified).** `src/state.rs:406-433`, `src/state_sources.rs:63-65,276-278` and `src/state_storage.rs:357-362`: demo initializers seed favourites, queue, lists, 842 minutes and a 14-day streak. Leaving demo clears a flag, not all state. Only the leftover player was demonstrated live.

- **D-11 · Linux run.** After adding the local folder (`src/state_sources.rs:64` sets `demo_mode = false`), Library shows only the local book ("1 Title") while mini-player still shows "The Lantern Keeper | What…" playing, 3h 29m left (`resize-390-local-lib.png`).
  Captures: [resize-390-local-lib](../plans/0001-audit/evidence/resize-390-local-lib.webp).

- **D-23 · Linux run.** Adding a real folder changed the twelve-book demo to one real title without warning (`resize-390-local-scan.png`). Finished count changed from two to zero.
  Additional evidence: [resize-390-local-scan](../plans/0001-audit/evidence/resize-390-local-scan.webp).

- **D-24 · Linux run.** `src/state_sources.rs:64,276` leaves demo after adding a source. The live demo Profile showed add buttons but no separate exit action (`resize-390-profile.png`).
  Additional evidence: [resize-390-profile](../plans/0001-audit/evidence/resize-390-profile.webp).

## Resolution

Separate sample and real state including transport, queue, lists, counters and clips. Explain replacement, provide Leave demo and discard demo state only on successful exit.

## Acceptance · Linux · Android · Web

Start demo playback, cancel an add, then add a real folder or server. Check player, lists, favourites, history and stats after restart. Try Leave demo separately. No seeded values leak or real records disappear.
