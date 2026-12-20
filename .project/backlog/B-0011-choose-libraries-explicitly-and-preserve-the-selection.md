---
document:
  type: "backlog-item"
  id: "B-0011"
  title: "Choose libraries explicitly and preserve the selection"
  description: "Audit S19, UI-08, OA-01, OA-02 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P1"
  scope: ["src/state_onboarding.rs", "src/state_sources.rs", "src/views/onboarding.rs", "src/views/settings.rs", "tests/app_tests.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0011 · Choose libraries explicitly and preserve the selection

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · feature

## Evidence at 41c0f50

- **S19 · Source review (static; runtime effect unverified).** `src/state_sources.rs:779–799`, `src/state_onboarding.rs:488–533`. Login silently chooses “Kids Audiobooks” or the first library; adding the account again makes the same choice. A missing preferred library also silently changes the source. Offer a library selector and explicit recovery when a configured library disappears.

- **UI-08 · Source review (static; runtime effect unverified).** `src/views/onboarding.rs:269-357`; `src/state_sources.rs:770-799`. New accounts always select “Kids Audiobooks” when present, otherwise the first book library. Users cannot select another library. Add a library selection step and source editor.

- **OA-01 · Capability review (static; runtime effect unverified).** `src/state_sources.rs:790-796` (`.min_by_key(|library| library.name != "Kids Audiobooks")`); live test also hardcodes the name `tests/app_tests.rs:1011-1014`. Any user server that happens to contain a library with that name gets it selected regardless of intent.

- **OA-02 · Capability review (static; runtime effect unverified).** Add-server form has only name/URL/user/password (`src/views/onboarding.rs:289-337`); `login_and_fetch_catalog` passes `preferred_library_id: None` (`src/state_sources.rs:770-777`); `fetch_libraries` is called only inside catalog load (`src/state_sources.rs:783-798`); Settings has no library control (`src/views/settings.rs:295-522`). Workaround (adding same server again) creates `srv-2` and duplicates the catalog. [ABS reference](https://www.audiobookshelf.org/docs/documentation/libraries/common-content/overview)

## Resolution

The setup copy promises “one or more Audiobookshelf servers” (`i18n/app/en.json:369`). Distinguish adding servers from choosing libraries. Remove the development-name preference. After sign-in list available libraries and persist stable choices. Support switching and multiple selections without duplicating the account; ask when an ID vanishes.

## Acceptance · Linux · Android · Web

Offer two book libraries including Kids Audiobooks in both orders. Select the other, restart, add the second, revoke one and refresh. Verify its records remain isolated, no silent substitution, and clear zero/one-library states.
