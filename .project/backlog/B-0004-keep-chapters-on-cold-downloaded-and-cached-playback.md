---
document:
  type: "backlog-item"
  id: "B-0004"
  title: "Keep chapters on cold downloaded and cached playback"
  description: "Audit P26, A1 — Build and immediate playback blockers"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/api.rs", "src/state_downloads.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0004 · Keep chapters on cold downloaded and cached playback

[PLAN-0001 · 00 · Build and immediate playback blockers](../plans/0001-audit/plan.md#stage-00) · P1 · bug

## Evidence at 41c0f50

- **P26 · Source review (static; runtime effect unverified).** `src/api.rs:247–289` obtains only tracks for downloading, while `src/state_downloads.rs:90–109` persists whichever catalog snapshot was available. `:360–395` plays the supplied book without fetching or merging chapter detail, unlike streaming (`src/state_network.rs:623–628`). Persist expanded metadata and use it for offline playback.

- **A1 · Android run.** After a cold start without opening detail, cached playback showed an empty chapter list, no effective Next and no chapter count for sleep (`77-de-chapters.png`, `79-next-chapter-noop.png`, `80-de-sleep-empty-chapters.png`). The Android run also saw chapter metadata during streaming but the book name after cached restart. A library response reported 0 chapter objects and numChapters=21. `src/state_downloads.rs:360-395` supplies the caller’s sparse book even when the manifest has chapters. Some manifests may themselves be sparse; the 21 count is a separate API example. For Der verrückte erste Schultag the run reported 12 chapters when streamed, then cached media-session description `Der verrückte erste Schultag, Spiel mit mir, Der verrückte erste Schultag` instead of `Kapitel 1, …`. The dump is a report excerpt, not a retained raw trace.
  Captures: [77-de-chapters](../plans/0001-audit/evidence/77-de-chapters.webp), [80-de-sleep-empty-chapters](../plans/0001-audit/evidence/80-de-sleep-empty-chapters.webp).
  Additional evidence: [82-chapters-streamed](../plans/0001-audit/evidence/82-chapters-streamed.webp).

## Resolution

Save expanded chapters with the track manifest. Merge fresh position and completion into the richest matching metadata before playback. Refresh old sparse manifests when online.

## Acceptance · Linux · Android

Download before visiting detail, then restart offline. Play via row, queue and Android shortcut. Compare every chapter and jump with streaming, including chapter sleep. Repeat with a warmed cache and a genuinely chapterless book.

**Web control.** Use a streamed book after a cold reload; check the same chapter list, seek and timer. Repeat with persisted media once browser downloads land.
