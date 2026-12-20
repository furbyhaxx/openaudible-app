---
document:
  type: "backlog-item"
  id: "B-0073"
  title: "Localize errors, counts, semantics and queue language"
  description: "Audit S41, UI-42, UI-43, UI-44, UI-45, OA-31, A15 — Accessibility, themes and languages"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "drift"
  priority: "P3"
  scope: ["i18n/app/de.json", "i18n/app/en.json", "src/api.rs", "src/api_native.rs", "src/api_web.rs", "src/model.rs", "src/state_network.rs", "src/state_onboarding.rs", "src/views/dialogs.rs", "src/views/onboarding.rs", "src/views/player_controls.rs", "src/views/player_panels.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0073 · Localize errors, counts, semantics and queue language

[PLAN-0001 · 09 · Accessibility, themes and languages](../plans/0001-audit/plan.md#stage-09) · P3 · drift

## Evidence at 41c0f50

- **S41 · Source review (static; runtime effect unverified).** `src/api.rs:451–466`, `src/api_native.rs:34–49`, `src/api_web.rs:16–23`, `src/state_network.rs:235,564–570`. Raw English API messages are directly toasted despite the localized UI. Map typed failures to translated messages.

- **UI-42 · Source review (static; runtime effect unverified).** `src/views/player_panels.rs:755,782`; `src/views/onboarding.rs:296`; `src/state_onboarding.rs:547,555-556`; `src/api.rs:451-465`. Steppers announce internal strings such as “Decrease sleep-hours”; invalid URLs and rejected credentials display English. Localize semantic field labels and user-facing errors.

- **UI-43 · Source review (static; runtime effect unverified).** `src/views/player_panels.rs:59,517,525`; `src/views/player_controls.rs:11-17`; `src/model.rs:350-357`; `i18n/app/en.json:156`; `i18n/app/de.json:338`. Decimal points and `h/m` bypass German formatting; “1 sessions” and “1 Tage Serie” are possible. Use localized number, duration and plural formatting.

- **UI-44 · Source review (static; runtime effect unverified).** `i18n/app/en.json:150,192-194,215,277-278,399-403`; `i18n/app/de.json:150,193-194,215,278`. “Up Next,” “Queue,” and “Playing Next” / “Nächste Titel,” “Warteschlange” refer to the same queue. Standardize the noun while distinguishing insert-first from append.

- **UI-45 · Source review (static; runtime effect unverified).** Both catalogs contain unused `app.exit`, `app.cancel`, `app.resume`, `book.read_by`, `book.listen_again_duration`, `book.play_duration`, `library.grid`, `player.no_clips`, `player.add_clip_plus` (`i18n/app/en.json:10-17,81,90-91,144,268,289`). `dialog.more_by_author` is computed only when the row is omitted (`src/views/dialogs.rs:207-225`). No missing EN/DE counterpart was apparent in the two catalogs. Remove stale keys or wire intended actions.

- **OA-31 · Capability review (static; runtime effect unverified).** Language segmented control hardcodes raw "English"/"Deutsch" (`src/views/settings.rs:48-51`); stats line "{{streak}} day streak" ignores plural/singular (`i18n/app/en.json:338`); German file has the new keys but `src/views/settings.rs` doesn't localize those two names.

- **A15 · Android run.** `87-clear-cache.png`; `i18n/app/de.json:338` uses a flat `{{streak}} Tage Serie … {{queued}} in Nächste Titel`, although `count.streak.one`/`count.streak.other` exist and Library Listen correctly shows “1 Tag in Folge” (`75-de-library.png`).
  Additional evidence: [87-clear-cache](../plans/0001-audit/evidence/87-clear-cache.webp).

## Resolution

Map typed failures and stepper names to translations. Use locale-aware plurals, decimals and durations. Choose one queue noun and distinguish insert versus append. Review language self-names, remove dead keys and unreachable fallback strings.

## Acceptance · Linux · Android · Web

In English and German check 0, 1 and 2 sessions, days and queued titles, decimal speed, durations, invalid URL, rejected login and playback error. Compare visible and spoken labels and both catalogs including unused keys.
