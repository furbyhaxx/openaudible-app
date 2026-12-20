---
document:
  type: "backlog-item"
  id: "B-0048"
  title: "Invalidate metadata and cover caches on change"
  description: "Audit P31, P32, S34 — Local ingestion and metadata"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/library_db.rs", "src/local/scan.rs", "src/state_covers.rs", "src/state_network.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0048 · Invalidate metadata and cover caches on change

[PLAN-0001 · 06 · Local ingestion and metadata](../plans/0001-audit/plan.md#stage-06) · P2 · bug

## Evidence at 41c0f50

- **P31 · Source review (static; runtime effect unverified).** `src/local/scan.rs:203–230,824–856` reuses the complete persisted record using only audio and cover fingerprints. Changing `metadata.json`, `audiobook.nfo`, `author.nfo` or `series.nfo` without touching audio preserves stale metadata. Include all contributing sidecars in the fingerprint or reapply parsed metadata.

- **P32 · Source review (static; runtime effect unverified).** `src/state_covers.rs:118–142,230–237` favors existing in-memory or disk bytes and discards replacement bytes. `src/library_db.rs:283–295` keys thumbnails by book ID only. Invalidate both caches when the source fingerprint changes.

- **S34 · Source review (static; runtime effect unverified).** `src/state_covers.rs:182–208,221–223`, `src/state_network.rs:146–155`, `src/library_db.rs:283–295`. Failed fetches are cached as missing with no reconnect retry; successful covers use ID-only cache keys without a content revision. Reopening an already cached detail bypasses retry as well. Expire transient failures and invalidate changed artwork.

## Resolution

Include contributing sidecars in fingerprints. Invalidate RAM and disk thumbnails on source revision and retry transient server failures without discarding good art.

## Acceptance · Linux · Android

Modify only metadata.json, audiobook.nfo, author.nfo and series.nfo in separate scans. Replace art under an unchanged name; fail and recover a cover request. Verify list, detail and restart without touching audio. Repeat the remote-art case on web.

**Web control.** Replace remote art and retry a failed request. No local scan actions.
