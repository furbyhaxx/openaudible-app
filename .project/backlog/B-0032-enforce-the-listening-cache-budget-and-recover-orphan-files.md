---
document:
  type: "backlog-item"
  id: "B-0032"
  title: "Enforce the listening-cache budget and recover orphan files"
  description: "Audit P07, P08, P25 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/downloads.rs", "src/state_downloads.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0032 · Enforce the listening-cache budget and recover orphan files

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P1 · bug

## Evidence at 41c0f50

- **P07 · Source review (static; runtime effect unverified).** `src/downloads.rs:57–59,206–221` counts only complete files and exempts the entire active book; `src/state_downloads.rs:227–232,330,348–356` accumulates every played track and evicts only after successful downloads. One large book alone can exceed the limit indefinitely. Budget per track, include partial files, and enforce on startup and unpinning.

- **P08 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:222–230` creates an in-memory cache manifest without saving it; `src/downloads.rs:250–257,284–289,324–369` only saves on completion and retains failed `.part` files. After restarting during the first track, the folder is invisible to usage and clearing. Persist pending manifests and reconcile orphaned files at startup.

- **P25 · Source review (static; runtime effect unverified).** `src/downloads.rs:175–179` updates recency only in memory; complete offline playback at `src/state_downloads.rs:391–395` never saves it. Persist touches asynchronously so recently replayed books are not evicted as old.

## Resolution

Account for partial bytes, evict by track rather than exempting an entire active book, persist recency and pending manifests. Reconcile on startup, unpin and clear. Stream without caching oversized tracks.

## Acceptance · Linux · Android

Cross 1 GB in one book, interrupt its first fetch, restart, touch an older track and unpin a large download. Compare actual unpinned bytes to usage and eviction order. Clear without deleting pins or interrupting playback.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
