---
document:
  type: "backlog-item"
  id: "B-0003"
  title: "Keep account tokens out of media URLs"
  description: "Audit OA-08 — Build and immediate playback blockers"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/api.rs", "src/api_web.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0003 · Keep account tokens out of media URLs

[PLAN-0001 · 00 · Build and immediate playback blockers](../plans/0001-audit/plan.md#stage-00) · P1 · bug

## Evidence at 41c0f50

- **OA-08 · Capability review (static; runtime effect unverified).** `src/api.rs:337-346,369-394` appends the account token to wasm cover and stream query strings. URLs can reach logs. Exposure to any particular log, history or referrer was not observed. Native paths already use authorization headers.

## Resolution

Use authorized same-origin requests for covers and a range-capable authenticated media path. Keep origin and base-path validation. Clear credentials on sign-out and redact diagnostics.

## Acceptance · Web

With a disposable login load art, play, jump across tracks and sign out. Inspect browser requests and sanitized proxy output: no account token in URLs, redirects or copied links. An expired session must stop protected fetches.

**Linux and Android control.** Confirm native authenticated cover and range requests still use headers and reject a different origin.
