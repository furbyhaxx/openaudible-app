---
document:
  type: "backlog-item"
  id: "B-0077"
  title: "Search beyond loaded title strings"
  description: "Audit OA-10 — Library discovery and statistics"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "feature"
  priority: "P2"
  scope: ["i18n/app/en.json", "src/model.rs", "src/views/search.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0077 · Search beyond loaded title strings

[PLAN-0001 · 10 · Library discovery and statistics](../plans/0001-audit/plan.md#stage-10) · P2 · feature

## Evidence at 41c0f50

- **OA-10 · Capability review (static; runtime effect unverified).** `Book::matches` checks title/author/narrator/series/genres substrings only (`src/model.rs:74-86`); Search tab filters `s.books` (`src/views/search.rs:12-23`); no server `/search`; no description/chapter/author normalization/diacritics. Search placeholder itself promises only title/author/narrator/series (`i18n/app/en.json:181-185`).

Check the [ABS API reference](https://api.audiobookshelf.org/) against the deployed server version and permissions. This is a proposed capability, not proof of endpoint support.

## Resolution

Combine source-scoped ABS search with local and offline results. Include metadata, descriptions, available chapters and podcast episodes once supported, normalize diacritics, deduplicate aliases and discard late responses.

## Acceptance · Linux · Android · Web

Search for a term only in a description, accented contributor and chapter. Type rapidly, change source, go offline and restore. No cross-source result or stale query; identify limited offline results.
