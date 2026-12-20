---
document:
  type: "backlog-item"
  id: "B-0060"
  title: "Align player hit targets and fit short landscape windows"
  description: "Audit D-02, UI-28, A5 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P1"
  scope: ["src/views/car_mode.rs", "src/views/now_playing.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0060 · Align player hit targets and fit short landscape windows

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P1 · bug

## Evidence at 41c0f50

- **D-02 · Linux run.** At 1280×800 Speed at (668,528) and (668,545) did nothing; (668,568) opened it. Car Mode and Timer responded near y=575 instead of y=530. At 390 wide Speed worked at (50,787). Compare `hover-crop.png`, `laptop-19-speed-low.png` and `resize-390-speed.png`. `src/views/now_playing.rs:458-493,533-553` lays out the shared tools row; independently measure + Clip before attributing it to the same cause.
  Captures: [hover-crop](../plans/0001-audit/evidence/hover-crop.webp), [laptop-19-speed-low](../plans/0001-audit/evidence/laptop-19-speed-low.webp).

- **UI-28 · Source review (static; runtime effect unverified).** `src/views/now_playing.rs:148-152,496-552`; `src/views/car_mode.rs:33,88,130-132,199-219`. Fixed cover and transport sizes, no vertical scrolling, and no height-based landscape adaptation. Car mode nominally requires about 590 points before safe-area insets. Add a height-aware layout and scroll fallback.

- **A5 · Android run.** `25-player-landscape.png`, `69-player-landscape2.png` (two-pane player shows no bottom row; cover runs off the screen edge). Tree after a swipe in landscape reported `Speed`, `Car Mode`, `Timer`, `+ Clip` at `[0,0][0,0]` (no scroll reveals them).
  Captures: [25-player-landscape](../plans/0001-audit/evidence/25-player-landscape.webp).

## Resolution

Use available height and safe insets for cover, transport, tools and car controls. Make short layouts scroll when needed. Compare painted bounds to pointer and semantic targets before changing offsets.

## Acceptance · Linux · Android · Web

At 1280×800 press the center and label of each tool and the old displaced coordinates. Resize to 700×600 and 390×844. Rotate Android mid-track. All four tools are reachable once, cover contained and bottom controls usable.
