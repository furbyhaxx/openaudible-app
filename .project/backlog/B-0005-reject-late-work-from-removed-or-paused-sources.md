---
document:
  type: "backlog-item"
  id: "B-0005"
  title: "Reject late work from removed or paused sources"
  description: "Audit S01, S27 — Accounts, onboarding and catalog lifecycle"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/sources.rs", "src/state_network.rs", "src/state_sources.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0005 · Reject late work from removed or paused sources

[PLAN-0001 · 01 · Accounts, onboarding and catalog lifecycle](../plans/0001-audit/plan.md#stage-01) · P1 · bug

## Evidence at 41c0f50

- **S01 · Source review (static; runtime effect unverified).** `src/state_sources.rs:236-251,601-614,695-716,745` and `src/sources.rs:283-291`: removal does not advance the global connection sequence. A late catalog can reinstall a session or credential, and a reused ID can target a replacement account. This does not prove the configuration row itself is recreated.

- **S27 · Source review (static; runtime effect unverified).** `src/state_sources.rs:695–716`, `src/state_network.rs:182–205,229–235,425–433,551–563`. Source removal stops only already-loaded playback and never invalidates `play_seq`/`detail_seq`. Late tasks can add stale records, cache removed details or start audio after removal. Fence callbacks by source identity and generation.

## Resolution

Fence catalog, detail, scan, play and credential completion by source lifetime and request generation. Invalidate on removal or pause before writing state.

## Acceptance · Linux · Android · Web

Delay each reply, remove A and configure B, then release A last. Neither A’s rows, session, keyring entry nor audio may return. B still works after restart.
