---
document:
  type: "backlog-item"
  id: "B-0037"
  title: "Show actual transfer status and explicit cancellation"
  description: "Audit P18, P19, A6, UI-33 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/downloads.rs", "src/state_downloads.rs", "src/views/detail.rs", "src/views/dialogs.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0037 · Show actual transfer status and explicit cancellation

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P2 · bug

## Evidence at 41c0f50

- **P18 · Source review (static; runtime effect unverified).** Cached tracks start with unknown sizes (`src/state_downloads.rs:211–219`); `src/downloads.rs:155–171` ignores newly supplied sizes when URLs match. `src/state_downloads.rs:278–285,300–304` discards response totals and uses a no-op clamp. Refresh incomplete track sizes, incorporate response totals and use indeterminate progress when unknown.

- **P19 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:174–179` inserts progress before network eligibility, and `:73–78` checks progress before Waiting. `src/views/detail.rs:670–675` therefore renders `0%` for queued, blocked jobs. Model queued, waiting, transferring and failed states separately.

- **A6 · Android run.** Cellular-only (Wi-Fi off, mobile data on, `mobile_downloads=false`), tap Download on *Wirbel um Mikosch*: pill shows `Downloading 0 %` (screenshot `103-mobile-waiting.png` at ~3 s and still 0 % after 20+ s; directory contains only `manifest.json`, no audio); turning Wi-Fi back on completes it immediately (`105-wifi-resumed.png` → `Downloaded`). Code: `download_status` (`src/state_downloads.rs:64-80`) checks `downloads.progress` before `preparing || pinned`; `queue_missing_tracks` inserts a `(0, total)` progress entry before any byte is fetched, so the `Waiting` status is never returned while the network gate blocks the job (`pump_downloads` checks `download_network_ok()`).
  Captures: [103-mobile-waiting](../plans/0001-audit/evidence/103-mobile-waiting.webp), [105-wifi-resumed](../plans/0001-audit/evidence/105-wifi-resumed.webp).

- **UI-33 · Source review (static; runtime effect unverified).** `src/views/detail.rs:663-683`; `src/views/dialogs.rs:309-322`. “Waiting to download” and “Downloading 50%” cancel on press without saying so; “Downloaded” opens a multipurpose menu. Expose explicit Cancel/Manage actions and preserve progress descriptions.

## Resolution

Distinguish preparation, queued, waiting for Wi-Fi, active, failed and complete. Reconcile totals from headers and fresh metadata; use indeterminate progress when unknown. Label Cancel and Manage separately.

## Acceptance · Linux · Android

Begin on cellular with mobile downloads off. Verify Waiting with no payload, resume on Wi-Fi, then exercise unknown and changed lengths. Percent stays within 0–100 and only a verified file shows complete. Cancel explicitly.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
