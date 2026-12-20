---
document:
  type: "backlog-item"
  id: "B-0079"
  title: "Browse individual authors, narrators and genres"
  description: "Audit UI-37, OA-14, OA-27 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["CHANGELOG.md", "i18n/app/en.json", "src/api.rs", "src/state_library.rs", "src/views/browse.rs", "src/views/detail.rs", "src/views/library_lists.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0079 · Browse individual authors, narrators and genres

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · feature

## Evidence at 41c0f50

- **UI-37 · Source review (static; runtime effect unverified).** `src/api.rs:532-534`; `src/views/detail.rs:161-182`; `src/views/browse.rs:216-227`; `CHANGELOG.md:40`. Tapping a multi-person credit finds only identical combined strings, not all books by each person. Preserve individual contributor identities and offer individual links.

- **OA-14 · Capability review (static; runtime effect unverified).** `src/views/library_lists.rs:71-97` has no narrator index. `src/state_library.rs:240-268` and `src/views/browse.rs:216-227` group trimmed display strings. `src/api.rs:564-574` reads authorName and narratorName; check the expanded item schema for individual identities.

- **OA-27 · Capability review (static; runtime effect unverified).** `src/state_library.rs:251-267` groups the loaded catalog. A book without genres falls under “Audiobooks” rather than an unknown-genre label (`src/views/browse.rs:233-237`, `i18n/app/en.json:179`).

Check the [ABS API reference](https://api.audiobookshelf.org/) against the deployed server version and permissions. This is a proposed capability, not proof of endpoint support.

## Resolution

Keep contributor IDs and arrays, expose narrator index and individual links, fetch relevant ABS metadata and give unknown genres an honest label. Retain local-only books.

## Acceptance · Linux · Android · Web

Use A with B, A alone, repeated names, multi-narrator credits and empty genre. Each link returns exactly the right works; index counts and offline fallback agree.
