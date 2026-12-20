---
document:
  type: "backlog-item"
  id: "B-0081"
  title: "Require explicit Android install and a compatible package"
  description: "Audit S10, S31 — Updates and documented behavior"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["CHANGELOG.md", "src/lib.rs", "src/state_updater.rs", "src/updater.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0081 · Require explicit Android install and a compatible package

[PLAN-0001 · 11 · Updates and documented behavior](../plans/0001-audit/plan.md#stage-11) · P1 · bug

## Evidence at 41c0f50

- **S10 · Source review (static; runtime effect unverified).** `src/lib.rs:54–57`, `src/state_updater.rs:219–239`, `src/updater.rs:569–575`, `CHANGELOG.md:57`. The close/quit hook invokes `apply_staged_update` on Android whenever automatic updates are enabled and a release is ready. Matching only `ReplacedBinary` afterward does not prevent the Android installer/permission side effect. Restrict automatic close-time installation to supported desktop targets.

- **S31 · Source review (static; runtime effect unverified).** `src/updater.rs:288-315` permits any .apk as a fallback for x86_64. An arm64-only listing can be selected by the generic suffix. Verify with a controlled asset list; no incompatible package was installed.

Android update download, installer launch and ABI selection were not exercised in the emulator audit.

## Resolution

Exclude Android from automatic close-time application. Match exact ABI or verified universal builds only. Distinguish no compatible build from up to date.

## Acceptance · Android

Present arm64-only, universal and x86_64 fixtures in different orders. Stage, background, quit and skip: zero installer invocations. Tap Update on compatible test devices and verify one explicit installer prompt, denial and recovery.

**Linux and web control.** Linux must ignore APK assets and preserve manual update behavior. The browser must offer no installer.
