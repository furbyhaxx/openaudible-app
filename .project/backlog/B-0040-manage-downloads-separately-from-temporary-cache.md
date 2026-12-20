---
document:
  type: "backlog-item"
  id: "B-0040"
  title: "Manage downloads separately from temporary cache"
  description: "Audit UI-34, D-09, A10, OA-17 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["README.md", "src/downloads.rs", "src/state_downloads.rs", "src/views/library.rs", "src/views/library_books.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0040 · Manage downloads separately from temporary cache

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P2 · feature

## Evidence at 41c0f50

- **UI-34 · Source review (static; runtime effect unverified).** `src/views/settings.rs:621-654`; `src/views/library_books.rs:45-117`; `src/views/library.rs:103-136`. Profile shows aggregate usage only, Library has no downloaded filter, and grid cards omit the downloaded badge. Provide a downloadable/offline collection and per-item management.

- **D-09 · Linux run.** `phone-90-downloads-actions.png` and `phone-91-clear-cache.png`: 42 MB of pinned audio remained after clearing cache, correctly. `README.md:13` refers to clearing the listening cache. The gap is separate management of downloads, not a broken cache clear.
  Captures: [phone-90-downloads-actions](../plans/0001-audit/evidence/phone-90-downloads-actions.webp).

- **A10 · Android run.** The Android run recorded 51 MB of downloads and 136 MB of cache. The attached Profile frame shows the section, not those totals. The earlier `44-downloads-full.png` citation actually shows update settings. Individual removal required the book menu (`46-book-menu.png`). `src/views/settings.rs:621-654` lacks a job list or bulk removal.
  Additional evidence: [38-profile](../plans/0001-audit/evidence/38-profile.webp).

- **OA-17 · Capability review (static; runtime effect unverified).** `src/downloads.rs:80-97` disables the web store. `src/state_downloads.rs:248-249` has no web worker. `src/views/settings.rs:621-654` only summarizes storage. Browser offline capability is a separate feature from native download management.

## Resolution

Add a downloaded filter, grid badges, job and usage list, per-book retry/removal and confirmed bulk removal. Keep Clear listening cache separate. Explain browser capabilities.

## Acceptance · Linux · Android

Pin two titles, stream another, go offline and find both in grid and list. Clear cache, remove one, cancel bulk delete then confirm. Verify files, totals, remaining playback and restart on both native platforms.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
