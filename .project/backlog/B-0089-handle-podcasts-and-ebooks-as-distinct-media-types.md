---
document:
  type: "backlog-item"
  id: "B-0089"
  title: "Handle podcasts and ebooks as distinct media types"
  description: "Audit OA-06 — Audiobookshelf integration and extensions"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["i18n/app/en.json", "src/api.rs", "src/model.rs", "src/state_sources.rs", "src/views/detail.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0089 · Handle podcasts and ebooks as distinct media types

[PLAN-0001 · 12 · Audiobookshelf integration and extensions](../plans/0001-audit/plan.md#stage-12) · P2 · feature

## Evidence at 41c0f50

- **OA-06 · Capability review (static; runtime effect unverified).** Libraries filtered to `media_type == "book"` (`src/state_sources.rs:788`); `Item` maps every item to a `Book` with no ebook/podcast branch (`src/api.rs:498-574`); UI always says "Audiobook" (`src/views/detail.rs:125`, `i18n/app/en.json:94`); ebook-only items fail at play with "no playable audio tracks" (`src/api.rs:299-301`). README doesn't state these limits. [ABS reference](https://audiobookshelf.org/docs/documentation/libraries/book-library/ebooks)

## Resolution

Before full support, annotate non-audio items and unsupported library types, disable misleading Play actions and state the current limits in the guide. Extend library selection and item identity. Add podcast subscription, episode browsing, playback, download and per-episode progress. Route ebook-only and companion files to a reader with separate saved location, never to an empty audio session.

## Acceptance · Linux · Android · Web

Interim gate in 11: show ebook-only items and podcast libraries as unsupported, offer no audio Play, start no audio session and state the limits in the guide. Then in 12 use a podcast feed with two episodes, ebook-only EPUB, PDF and comic archives plus an audiobook with companion text. Resume each on another device. Check episode downloads, EPUB/PDF/CBZ/CBR support, unsupported formats, permissions and independent reading and listening positions.
