---
document:
  type: "backlog-item"
  id: "B-0062"
  title: "Identify the book and label chapter time clearly"
  description: "Audit D-06, D-16, A16 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/mini_player.rs", "src/views/now_playing.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0062 · Identify the book and label chapter time clearly

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · bug

## Evidence at 41c0f50

- **D-06 · Linux run.** `src/views/now_playing.rs:186-216` shows only chapter_title in narrow mode. With a chapter, the demo book title was readable only on the cover (`resize-390-player.png`); without a chapter this field falls back to the book title. Wide mode adds the book name (`laptop-06-nowplaying.png`).
  Captures: [resize-390-player](../plans/0001-audit/evidence/resize-390-player.webp).

- **D-16 · Linux run.** "3h 37m left" center and "-00:42"/"-1:09:26" right (`phone-48-nowplaying-error.png`, `phone-143-after-car-exit.png`, `laptop-06-nowplaying.png`); right is chapter remaining. In the full-book scrubber mode the middle becomes "Book · 3h 37m left" (`phone-151-scrubber-full.png`), less confusing than the default.
  Additional evidence: [phone-143-after-car-exit](../plans/0001-audit/evidence/phone-143-after-car-exit.webp).

- **A16 · Android run.** `87-crop-mini.png`: “Der verrückte erste Schultag |…” (`src/views/mini_player.rs:26-37` builds one headline `"{title} | {chapter}"`).
  Captures: [87-crop-mini](../plans/0001-audit/evidence/87-crop-mini.webp).

## Resolution

Show title, author and chapter without relying on cover text. Separate mini-player title from chapter and label both remaining-time scopes.

## Acceptance · Linux · Android · Web

Use missing cover, long German title, identical chapter names and no chapters. Switch scrubber mode, collapse and reopen. Book identity stays readable; chapter and book times agree with their ranges.
