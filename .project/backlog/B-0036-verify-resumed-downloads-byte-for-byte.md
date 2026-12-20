---
document:
  type: "backlog-item"
  id: "B-0036"
  title: "Verify resumed downloads byte for byte"
  description: "Audit P12 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/downloads.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0036 · Verify resumed downloads byte for byte

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P1 · bug

## Evidence at 41c0f50

- **P12 · Source review (static; runtime effect unverified).** `src/downloads.rs:324–371` accepts any HTTP 206 response, appends without checking `Content-Range`, and verifies only the response length, not the expected whole-file size or revision. HTTP 416 leaves the same unusable partial file for every retry. Validate the range and object identity, restart invalid partials, and compare final size with the manifest.

## Resolution

Validate range start, total, revision and final length before publishing. Restart safely after a full response, invalid or missing range, changed entity or unsatisfiable partial.

## Acceptance · Linux · Android

Interrupt a known fixture. Serve valid and wrong-offset 206, truncated data, changed validator, 200 and 416. Compare the final bytes with the original complete object; no incomplete track is marked playable.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
