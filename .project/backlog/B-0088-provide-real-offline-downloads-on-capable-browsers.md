---
document:
  type: "backlog-item"
  id: "B-0088"
  title: "Provide real offline downloads on capable browsers"
  description: "Audit WEB-OFFLINE — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["src/api_web.rs", "src/downloads.rs", "src/state_downloads.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0088 · Provide real offline downloads on capable browsers

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P2 · feature

## Evidence at 41c0f50

- **WEB-OFFLINE · Comparison table (static; runtime effect unverified).** Comparison table, Offline downloads: `src/downloads.rs:80-97` gives wasm no store root; `src/state_downloads.rs:248-249` supplies an empty web start operation. Browser persistence and offline launch require separate implementation.

## Resolution

The [mobile comparison](https://github.com/advplyr/audiobookshelf-app) does not establish browser parity. This is a proposed extension. Design origin- and account-scoped storage, a cached application shell, resumable range reads and quota-aware eviction. Expose browser downloads only after the complete path works; explain denied or private storage.

## Acceptance · Web

Pin a multi-track book on a secure origin, reload completely offline, seek and reconnect. Test quota exhaustion, eviction, two accounts, storage clearing and sync recovery. Verify no usable private bytes leak through shared caches.

**Linux and Android control.** Pin, restart offline and play the same book from native disk. Verify no shared browser cache or quota assumption.
