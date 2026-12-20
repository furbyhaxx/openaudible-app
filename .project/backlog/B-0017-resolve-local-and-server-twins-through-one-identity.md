---
document:
  type: "backlog-item"
  id: "B-0017"
  title: "Resolve local and server twins through one identity"
  description: "Audit S07, P14, S25, P29 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/state.rs", "src/state_library.rs", "src/state_network.rs", "src/state_progress.rs", "src/state_shortcuts.rs", "src/state_sources.rs", "src/views/player_panels.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0017 · Resolve local and server twins through one identity

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P1 · bug

## Evidence at 41c0f50

- **S07 · Source review (static; runtime effect unverified).** `src/state_progress.rs:146–163,193–206,254–261`, `src/state_sources.rs:333–341`, `src/state_network.rs:480–494`. Explicit finished actions reach the server twin, but normal local playback only records local progress and never checks remote changes. Fallback streaming directly calls `play_server` without the preflight check. Route both copies through one identity and reconciliation path.

- **P14 · Source review (static; runtime effect unverified).** `src/state_sources.rs:333–340` selects a local book as the visible identity. `src/state_progress.rs:193–207,254–261` saves listening progress locally and rejects remote checks for that identity, although explicit finished marks do reach its server twin (`:150–163`). Use the linked server identity for checks and progress while retaining local audio.

- **S25 · Source review (static; runtime effect unverified).** `src/state_sources.rs:327–343`, `src/state_library.rs:89–98,290–294`, `src/views/player_panels.rs:945–949`, `src/state_shortcuts.rs:85–93`. A previously saved server ID stops resolving once its local twin becomes visible. Existing references disappear or are skipped, including pinned playback links. Resolve aliases consistently in every consumer.

- **P29 · Source review (static; runtime effect unverified).** `src/state_sources.rs:333–342` hides the server ID, but `src/state.rs:480–486` does not resolve it through `server_copies`. `src/state_library.rs:89–97` consequently drops queued server IDs; server bookmarks remain associated with the hidden ID (`src/state_sources.rs:267–275`). Resolve aliases for all persisted book associations.

## Resolution

Keep both aliases usable for playback, progress checks, queue, links, bookmarks and collections. Prefer local bytes and use only the associated server account for sync.

## Acceptance · Linux · Android

Save server references first, add the matching local book, play locally and change position remotely. Resolve the conflict, toggle each source and restart. One row, valid links and the selected server position must survive.

**Web control.** Use two server sources with similar titles. Keep distinct identities and positions; no local folder path is offered.
