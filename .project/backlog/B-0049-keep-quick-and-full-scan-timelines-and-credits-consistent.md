---
document:
  type: "backlog-item"
  id: "B-0049"
  title: "Keep quick and full scan timelines and credits consistent"
  description: "Audit P33, P34, P35 — Local ingestion and metadata"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/local/scan.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0049 · Keep quick and full scan timelines and credits consistent

[PLAN-0001 · 06 · Local ingestion and metadata](../plans/0001-audit/plan.md#stage-06) · P2 · bug

## Evidence at 41c0f50

- **P33 · Source review (static; runtime effect unverified).** Quick indexing generates zero-duration chapters (`src/local/scan.rs:553–558,623–645`); on-demand enrichment only replaces empty chapter lists (`:371–377`) and sorts without the disc-directory logic used at `:767–778`. Use the same full enrichment and ordering pipeline for both paths.

- **P34 · Source review (static; runtime effect unverified).** `src/local/scan.rs:348–381` fills selected empty fields only and never updates title, subtitle or language from the probe, unlike `:618–661`. This can prevent deduplication or falsely match different languages until another scan completes. Reuse the normal metadata precedence rules.

- **P35 · Source review (static; runtime effect unverified).** `src/local/scan.rs:623–631,333–342` replaces each file’s chapter table with one synthetic chapter, even when each M4B contains many chapters. Offset and concatenate embedded chapters, falling back to file titles only when needed.

## Resolution

Share disc ordering, tag precedence and enrichment. Replace placeholder chapters and concatenate embedded chapters at correct offsets, synthesizing only for files without chapters.

## Acceptance · Linux · Android

Open a two-disc book mid-scan with tracks 2 and 10, embedded M4B chapters and conflicting filenames. Compare titles, subtitles, language, deduplication and chapter jumps before and after a full scan and restart.

**Web control.** Open an equivalent streamed multi-disc item and compare its chapter timeline. No native scan UI.
