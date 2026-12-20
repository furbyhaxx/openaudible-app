---
document:
  type: "backlog-item"
  id: "B-0047"
  title: "Disambiguate active and default audio outputs"
  description: "Audit A13, UI-49 — Background audio and system integration"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P3"
  scope: ["src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0047 · Disambiguate active and default audio outputs

[PLAN-0001 · 05 · Background audio and system integration](../plans/0001-audit/plan.md#stage-05) · P3 · bug

## Evidence at 41c0f50

- **A13 · Android run.** `84-de-audio-output.png` shows two sdk_gphone64_x86_64 rows with the same name. The selected row has a check. Device roles and actual sound routing were not verified.
  Captures: [84-de-audio-output](../plans/0001-audit/evidence/84-de-audio-output.webp).

- **UI-49 · Source review (static; runtime effect unverified).** `src/views/player_panels.rs:351,369-401`. If the selected output differs from the OS default, both appear checked, with no accessible selection state. Distinguish active from default.

## Resolution

Name routes by type where labels collide. Announce active and default separately and update on disconnect.

## Acceptance · Linux · Android

Use two same-name endpoints. Route away from the default and back, then disconnect. Verify actual output, one active selection, a distinct default marker and accessible names.

**Web control.** Check the default route and clear capability handling where browser output selection is unavailable.
