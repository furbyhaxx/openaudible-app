---
document:
  type: "backlog-item"
  id: "B-0024"
  title: "Honor the most recent playback request"
  description: "Audit S09, P17 — Playback intent and track transitions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state_downloads.rs", "src/state_network.rs", "src/state_progress.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0024 · Honor the most recent playback request

[PLAN-0001 · 03 · Playback intent and track transitions](../plans/0001-audit/plan.md#stage-03) · P1 · bug

## Evidence at 41c0f50

- **S09 · Source review (static; runtime effect unverified).** `src/state_network.rs:260–295,407–429,546–560`, `src/state_downloads.rs:360–395`, `src/state_progress.rs:242–251,423–435`. The generation advances only after preflight for some paths, and not at all for downloaded playback or `resume_checked`. An earlier stream/local preparation can therefore take over after a newer downloaded book starts or the previous book resumes. Invalidate prior intent when the user requests playback, including preflight and downloaded paths.

- **P17 · Source review (static; runtime effect unverified).** `src/state_network.rs:527–548` takes the downloaded fast path before advancing `play_seq`; `src/state_downloads.rs:392–395` activates the book without cancelling previous work. Earlier local or server callbacks at `src/state_network.rs:425–429,551–555` still pass their sequence check. Allocate the playback generation at every new play intent.

## Resolution

Advance a play generation before preflight, resume, cache lookup, or local and stream preparation. Check it before every side effect, including media publication.

## Acceptance · Linux · Android · Web

Hold A at each async boundary. Start downloaded B, resume C or cancel, then release A. Only the latest intent owns audio, mini-player, clock and notification.
