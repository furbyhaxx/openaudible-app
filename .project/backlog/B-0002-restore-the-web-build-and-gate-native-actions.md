---
document:
  type: "backlog-item"
  id: "B-0002"
  title: "Restore the web build and gate native actions"
  description: "Audit P01, WEB, UI-24 — Build and immediate playback blockers"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/downloads.rs", "src/state.rs", "src/state_downloads.rs", "src/views/onboarding.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0002 · Restore the web build and gate native actions

[PLAN-0001 · 00 · Build and immediate playback blockers](../plans/0001-audit/plan.md#stage-00) · P1 · bug

## Evidence at 41c0f50

- **P01 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:104-109,138-143` calls `Store::save` outside a target guard. Its implementation is in `src/downloads.rs:237-238,271-280` under native-only cfg. `src/state.rs:37-38` includes the caller on wasm.

- **WEB · Compiler output.** On 41c0f50, `kache targets lease -- cargo check --target wasm32-unknown-unknown --lib` exited 101: E0599, no method named `save` on `downloads::Store`, `src/state_downloads.rs:108:27` and `:142:31`. The output-filter pipeline previously masked that exit status.

- **UI-24 · Source review (static; runtime effect unverified).** `src/views/onboarding.rs:61-72,434-451`, `src/views/settings.rs:100-102,192-245,621-653`: check Ready, storage cards and update copy against disabled wasm backends. The update mode selector already has a web guard. No browser UI could be exercised while compilation failed.

## Resolution

Compile disk operations only with a real backend. Derive onboarding, book menus, Profile and update actions from the same capability checks; remove silent dispatch to an empty worker.

## Acceptance · Web

Check wasm directly, bundle and open it. Visit Welcome, Ready, Profile and a book. No unavailable folder, update or download action is offered. Native storage and update actions remain reachable.

**Linux and Android control.** Exercise native folder, download and update actions and verify each reaches its real backend.
