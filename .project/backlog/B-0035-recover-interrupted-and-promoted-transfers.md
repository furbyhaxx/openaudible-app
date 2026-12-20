---
document:
  type: "backlog-item"
  id: "B-0035"
  title: "Recover interrupted and promoted transfers"
  description: "Audit P11, P21, P23 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state.rs", "src/state_downloads.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0035 · Recover interrupted and promoted transfers

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P1 · bug

## Evidence at 41c0f50

- **P11 · Source review (static; runtime effect unverified).** For an interruption while the network still reports online, `src/state_downloads.rs:333–345` removes progress and all queued jobs while leaving the manifest pinned. `:76–78` then reports Waiting; `src/state_network.rs:34–38` only pumps existing jobs. The UI offers removal rather than retry. Requeue recoverable failures with backoff and expose a retry action.

- **P21 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:187–195` promotes queued jobs but ignores a matching in-flight cache job. Its failure subsequently follows the non-pinned branch at `:333–341`, leaving the pinned book incomplete. Track pin ownership independently from the worker’s copied job flags.

- **P23 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:340–345` clears `around`; every subsequent `src/state.rs:805` poll can enqueue the same failed track again, including when paused. Back off failures, distinguish permanent HTTP errors, and stop speculative work when no longer relevant.

The emulator run tested waiting for Wi-Fi, not a dropped transfer.

## Resolution

Preserve pin intent across running cache jobs, reconstruct missing work, back off transient failures and stop permanent failures with a visible Retry.

## Acceptance · Linux · Android

Drop a connection without changing network type, pin a running stream, return 404 while paused, then recover. Verify bounded request count, retry after restart and complete offline playback.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
