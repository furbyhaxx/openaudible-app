---
document:
  type: "backlog-item"
  id: "B-0052"
  title: "Make folder selection failures and long paths understandable"
  description: "Audit D-10, A23 — Local ingestion and metadata"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/state_onboarding.rs", "src/views/onboarding.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0052 · Make folder selection failures and long paths understandable

[PLAN-0001 · 06 · Local ingestion and metadata](../plans/0001-audit/plan.md#stage-06) · P2 · bug

## Evidence at 41c0f50

- **D-10 · Linux run.** `src/state_onboarding.rs:214-237` and `src/views/onboarding.rs:112-144,208-224`: Browse Folder on Linux without a portal opened no window and showed no feedback (`resize-390-browse-dialog.png`). Manual entry and scanning worked. Distinguish an unavailable picker from voluntary cancellation.
  Additional evidence: [resize-390-browse-dialog](../plans/0001-audit/evidence/resize-390-browse-dialog.webp).

- **A23 · Android run.** `06-local-folder-filled.png` — `content://com.android.externalstorage.documents/tree/primary%3AAudiobooks` is hard-cut at the field edge.
  Additional evidence: [06-local-folder-filled](../plans/0001-audit/evidence/06-local-folder-filled.webp).

## Resolution

Show a readable path while retaining the full document handle. Explain failed picker launches and keep a usable manual path on desktop. Cancel without mutating selection.

## Acceptance · Linux · Android

On Linux try with and without a portal, enter a path manually and scan. On Android pick a long URI and revoke permission. Check readable selection, accessible full path, recovery and no silent button.

**Web control.** Check Welcome, Ready and Profile for absent native-folder actions. Adding a server still works.
