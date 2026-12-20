---
document:
  type: "backlog-item"
  id: "B-0054"
  title: "Edit and delete the exact clip selected"
  description: "Audit UI-05, UI-06, D-19, OA-18 — Clips, lists and queue membership"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["i18n/app/en.json", "src/state_library.rs", "src/views/book_row.rs", "src/views/car_mode.rs", "src/views/mod.rs", "src/views/now_playing.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0054 · Edit and delete the exact clip selected

[PLAN-0001 · 07 · Clips, lists and queue membership](../plans/0001-audit/plan.md#stage-07) · P1 · bug

## Evidence at 41c0f50

- **UI-05 · Source review (static; runtime effect unverified).** `src/views/now_playing.rs:615-619`; `src/views/player_panels.rs:929-940`; `src/state_library.rs:355-388`. Edit opens an empty composer without an existing bookmark ID or time. Saving uses the current playback position. Preserve the original clip, populate its fields and update it explicitly.

- **UI-06 · Source review (static; runtime effect unverified).** `src/state_library.rs:351-352,378-385,398-405`. Creation replaces anything in the same integer second; deletion removes every mark within 0.5 seconds, including marks across second boundaries. Use stable bookmark IDs and non-destructive creation.

- **D-19 · Linux run.** `src/state_library.rs:351-395`; `phone-52-addclips.png`, `phone-55-clip-pencil.png`, `phone-132-clip-composer.png`. + Clip saved immediately. The Edit snackbar disappeared automatically; the composer remained reachable via Clips → pencil. Clip timestamps use mixed formats (`48:30` vs `2:05:45` vs chapter `00:00:00`).
  Additional evidence: [phone-52-addclips](../plans/0001-audit/evidence/phone-52-addclips.webp), [phone-55-clip-pencil](../plans/0001-audit/evidence/phone-55-clip-pencil.webp).

- **OA-18 · Capability review (static; runtime effect unverified).** Detail, swipe and car actions save an untitled clip immediately (`src/views/mod.rs:179-187`, `src/views/book_row.rs:207-214`, `src/views/car_mode.rs:176-193`). The player composer (`src/views/player_panels.rs:889-943`) accepts notes but lacks an existing identity. “Save clip”, “Clips & Notes” and “Bookmark” refer to related actions (`i18n/app/en.json:84,213,235,263-274`).

## Resolution

Give each clip a stable identity and immutable captured position. Keep quick save, prefill Edit and expose it from the list after the toast expires. Unify clip names and timestamps across entry points.

## Acceptance · Linux · Android · Web

Save two clips in one second and two straddling a second boundary. Advance playback, edit the first note and delete a neighbor. Check exact times, notes and counts after restart from detail, swipe, car mode and player.
