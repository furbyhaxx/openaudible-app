---
document:
  type: "backlog-item"
  id: "B-0034"
  title: "Cancel every phase of a download safely"
  description: "Audit P10, UI-04, P22 — Download integrity and storage"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/downloads.rs", "src/state_downloads.rs", "src/views/detail.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0034 · Cancel every phase of a download safely

[PLAN-0001 · 04 · Download integrity and storage](../plans/0001-audit/plan.md#stage-04) · P1 · bug

## Evidence at 41c0f50

- **P10 · Source review (static; runtime effect unverified).** `src/views/detail.rs:663–669` offers cancellation while preparing. `src/state_downloads.rs:97–123,127–147` does not cancel or invalidate the preparation worker, which can pin, save and queue the book after the removal confirmation. Use per-book cancellation generations through preparation and transfer.

- **UI-04 · Source review (static; runtime effect unverified).** `src/views/detail.rs:663-675`; `src/state_downloads.rs:97-121,127-147`. Waiting includes preparation; cancellation never invalidates the preparing request, whose completion pins and queues the book again. Track and cancel preparation by attempt.

- **P22 · Source review (static; runtime effect unverified).** `src/state_downloads.rs:144–170` schedules asynchronous deletion of the same deterministic folder used by the next download. `src/downloads.rs:272–280` also shares one temporary manifest name between concurrent saves. Serialize mutations per book or isolate generations and use unique temporary files.

## Resolution

Give preparation, transfer, manifest writes and deletion a per-book generation. Serialize file publication and prevent old deletes affecting a new request.

## Acceptance · Linux · Android

Cancel while fetching metadata and again mid-transfer. Re-add immediately and deliver stale completions out of order. Restart: no resurrected job, missing new files or leftover temporary manifests.

**Web control.** Before browser storage support, verify streaming works and no dead disk controls appear. Once supported, repeat the transfer case with origin storage, including quota and eviction; use a metering simulation only if supported.
