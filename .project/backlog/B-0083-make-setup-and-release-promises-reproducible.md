---
document:
  type: "backlog-item"
  id: "B-0083"
  title: "Make setup and release promises reproducible"
  description: "Audit S42, P48, UI-51, A21, OA-25, OA-32 — Updates and documented behavior"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "drift"
  priority: "P2"
  scope: ["CHANGELOG.md", "README.md", "i18n/app/en.json", "src/api.rs", "src/model.rs", "src/state_sources.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0083 · Make setup and release promises reproducible

[PLAN-0001 · 11 · Updates and documented behavior](../plans/0001-audit/plan.md#stage-11) · P2 · drift

## Evidence at 41c0f50

- **S42 · Source review (static; runtime effect unverified).** `README.md:3,13,52`, `i18n/app/en.json:370`, `CHANGELOG.md:19`. The button is “Try Demo Library,” not “Use Demo Library”; the final README walkthrough promises duplicate entries despite the documented one-copy behavior. Correct both instructions.

- **P48 · Source review (static; runtime effect unverified).** `README.md:13` says matched books appear once; `:52` says the exact development fixtures appear twice. Update the setup example to describe the actual matching and fallback behavior.

- **UI-51 · Source review (static; runtime effect unverified).** `README.md:3,13,52`; `i18n/app/en.json:370`; `src/state_sources.rs:333-343`. The button is “Try Demo Library”; the README both promises deduplication and says duplicates appear twice. Align wording with actual behavior.

- **A21 · Android and README.** `README.md:13,52` gives opposing instructions. The Android run showed 54 merged from two sources, six local, 54 server and 54 total (`10b-server-result.png`, `14-library-local-filter.png`).
  Additional evidence: [10b-server-result](../plans/0001-audit/evidence/10b-server-result.webp).

- **OA-25 · Capability review (static; runtime effect unverified).** `README.md:52` says "The same books exist in both sources, so each appears twice", while `README.md:13` and `CHANGELOG.md:19` say a local+server book shows once as the local copy (dedupe implemented in `src/state_sources.rs` rebuild + `src/model.rs:476-484`).

- **OA-32 · Capability review (static; runtime effect unverified).** `README.md:11-19` and `CHANGELOG.md:16-24,39-42` describe offline, Wi-Fi, finish and shortcut behavior. The emulator verified Wi-Fi recovery and launch links. The browser has no disk store and the ABS response to `markAsFinishedTimeRemaining` still needs a boundary test (`src/api.rs:319-333`).

`README.md:11` still needs proof of pause, resume and track advance behind a secure lock, plus real wired, Bluetooth and external speaker disconnection. The synthetic event does not cover these.

## Resolution

Document currently supported media types and mark podcast and ebook limitations until their own playback and reading flows pass. Correct demo wording and the duplicate example. Document platform-specific downloads, cache versus pins, login persistence, progress versus session or bookmark sync, shortcuts and shortcut focus rules. Verify finish behavior against the server version before promising parity.

## Acceptance · Linux · Android · Web

Follow the guide from clean profiles. Compare six overlapping local titles plus 54 server titles against 54 unique rows. Test short and long books just inside, on and outside the 5% or 180-second cap. Read server marks independently; correct differences or qualify the claim.
