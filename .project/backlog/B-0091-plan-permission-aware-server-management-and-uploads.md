---
document:
  type: "backlog-item"
  id: "B-0091"
  title: "Plan permission-aware server management and uploads"
  description: "Audit ADMIN — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P3"
  scope: ["src/api.rs", "src/views/detail.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0091 · Plan permission-aware server management and uploads

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P3 · feature

## Evidence at 41c0f50

- **ADMIN · Comparison table (static; runtime effect unverified).** Comparison table, Metadata/admin: `src/api.rs:204-246,292-335` exposes catalog reads and playback writes. `src/views/detail.rs:93-125` and `src/views/settings.rs:295-522` provide no metadata editing, upload or server library administration flow.

## Resolution

The original comparison describes a deliberately read-only client for library administration. Keep that boundary pending a product decision. If expanded, separate administrative actions from the listening UI. Check permissions for metadata editing, uploads and library management. Preview changes, confirm destructive actions and recover interrupted transfers.

## Acceptance · Linux · Android · Web

Use isolated admin and listener accounts. Edit metadata, upload a test item and manage a disposable library. Check cancellation, denied access, concurrent change, refresh on another client and preservation of the original on failure.
