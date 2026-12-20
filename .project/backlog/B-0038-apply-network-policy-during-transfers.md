---
document:
  type: "backlog-item"
  id: "B-0038"
  title: "Apply network policy during transfers"
  description: "Audit P20, D-15 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_downloads.rs", "src/state_network.rs", "src/state_storage.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0038 · Apply network policy during transfers

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P2 · bug

## Evidence at 41c0f50

- **P20 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:235–245,266–289` checks metering before dispatch only. `src/state_network.rs:32–39` and `src/state_storage.rs:381–384` never suspend an in-flight download when Wi-Fi disappears or mobile permission is revoked. Cancel and requeue the current pinned transfer without losing its partial file.

- **D-15 · Linux run.** `src/views/settings.rs:640-647` shows mobile-data preferences on Linux (`phone-88-downloads-card.png`). `src/state_downloads.rs:83-85` uses network metering. Determine whether the desktop backend can report it before hiding the setting.
  Additional evidence: [phone-88-downloads-card](../plans/0001-audit/evidence/phone-88-downloads-card.webp).

No mid-transfer network handover was tested live.

## Resolution

React to metering and setting changes mid-transfer, preserving resumable data. Expose the switch only where a metering signal is meaningful.

## Acceptance · Linux · Android

Switch Wi-Fi to cellular mid-file and revoke permission during transfer. Bytes stop until eligible and resume once. Check desktop with and without metering support; no meaningless switch.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
