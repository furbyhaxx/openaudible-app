---
document:
  type: "backlog-item"
  id: "B-0050"
  title: "Distinguish invalid audio from temporary probe failures"
  description: "Audit P36, P47 — Local ingestion and metadata"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/local/asf.rs", "src/local/probe.rs", "src/local/scan.rs", "src/playable.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0050 · Distinguish invalid audio from temporary probe failures

[PLAN-0001 · 06 · Local ingestion and metadata](../plans/0001-audit/plan.md#stage-06) · P2 · bug

## Evidence at 41c0f50

- **P36 · Source review (static; runtime effect unverified).** `src/local/probe.rs:278–280` maps every demux error, including reader I/O failures, to `NotAudio`; `src/playable.rs:112–133` persists that verdict until the file changes. `src/local/scan.rs:668` marks attempted probing complete even for unopened files. Distinguish unavailable providers from confirmed invalid audio and retry transient failures.

- **P47 · Source review (static; runtime effect unverified).** `src/local/asf.rs:23–29,37–50` validates only the ASF header, yet `src/local/probe.rs:31–36` unconditionally reports playable; failed playback rechecks the same header. Verify an audio stream or report an unknown verdict instead.

## Resolution

Preserve unknown and unavailable states, validate real ASF audio streams and retry temporary reads. Cache a definitive negative only after reliable verification.

## Acceptance · Linux · Android

Test a metadata-only ASF, a valid track and a transient short read or permission failure. Restore access without editing the file. Only verified non-audio stays hidden.

**Web control.** Handle malformed server audio without permanently hiding the row. No native probe UI.
