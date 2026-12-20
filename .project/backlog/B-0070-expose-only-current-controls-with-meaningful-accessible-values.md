---
document:
  type: "backlog-item"
  id: "B-0070"
  title: "Expose only current controls with meaningful accessible values"
  description: "Audit A8, UI-31, UI-40, A18, UI-48 — Accessibility, themes and languages"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/book_row.rs", "src/views/dialogs.rs", "src/views/home.rs", "src/views/library.rs", "src/views/mini_player.rs", "src/views/mod.rs", "src/views/now_playing.rs", "src/views/player_controls.rs", "src/views/player_panels.rs", "src/views/player_queue.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0070 · Expose only current controls with meaningful accessible values

[PLAN-0001 · 09 · Accessibility, themes and languages](../plans/0001-audit/plan.md#stage-09) · P2 · bug

## Evidence at 41c0f50

- **A8 · Android run.** With detail covering the library, the recorded UI tree still exposed underlying Open, Play and More rows as clickable with bounds. Touch went to detail. TalkBack activation was not tested. `src/views/mod.rs:49-148` composes the stack; the original tree was not retained. Capture a fresh accessibility dump.

- **UI-31 · Source review (static; runtime effect unverified).** `src/views/book_row.rs:17-49,84-115,233-237`; `src/views/library.rs:145-170`; `src/views/player_panels.rs:1002-1029,1048-1049`; `src/views/dialogs.rs:121-143`. Author, progress, download status, clip time/note and sort selection are visually rendered but omitted from accessible labels or hidden. Add descriptions, selection state and book-specific action names.

- **UI-40 · Source review (static; runtime effect unverified).** `src/views/now_playing.rs:303-315,459-485,705-744`; `src/views/mini_player.rs:252-259`; `src/views/player_controls.rs:35-54`. Controls expose generic names but hide current rate, remaining time and skip seconds. Include values and state in the accessible descriptions.

- **A18 · Android run.** Tree on Home shows both `Button desc="Refresh library" [922,148][1038,264]` and `View desc="Refresh library" [0,285][1080,1990]` wrapping the `ListView`; `avd.py tap --desc "Refresh library"` matched multiple. `src/views/home.rs:151-152` passes `home.refresh_library` to `PullToRefresh`, which labels its scroll container with the action string.

- **UI-48 · Source review (static; runtime effect unverified).** `src/views/player_queue.rs:17-32`. The shared close button always announces “Close chapters.” Use a panel-specific or generic Close label.

Tree observations above are excerpts recorded in the Android report. Raw accessibility dumps were not preserved.

## Resolution

Hide covered routes, restore focus on return and distinguish refresh region from action. Include author, progress, download, clip time and note, sort state, speed, timer, skip duration and correct panel close labels.

## Acceptance · Linux · Android · Web

Navigate list to detail to player with TalkBack, desktop reader and browser accessibility tree. Try activating background rows. Traverse controls, clips, sort and Up Next; verify spoken values, one refresh action and focus restoration.
