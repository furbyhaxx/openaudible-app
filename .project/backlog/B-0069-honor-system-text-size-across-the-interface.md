---
document:
  type: "backlog-item"
  id: "B-0069"
  title: "Honor system text size across the interface"
  description: "Audit A4 — Accessibility, themes and languages"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/theme.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0069 · Honor system text size across the interface

[PLAN-0001 · 09 · Accessibility, themes and languages](../plans/0001-audit/plan.md#stage-09) · P2 · bug

## Evidence at 41c0f50

- **A4 · Android run.** Android Library at font scales 1.0 and 1.3 looked unchanged (`34-library-dark.png`, `36-library-dark-font13.png`). A cold start at 1.3 retained the same header bounds `[42,162][754,251]` (`106-home-font13-cold.png`). Check glyph measurements as well as `src/theme.rs:23-80` before assigning the cause.
  Additional evidence: [34-library-dark](../plans/0001-audit/evidence/34-library-dark.webp), [36-library-dark-font13](../plans/0001-audit/evidence/36-library-dark-font13.webp).

## Resolution

Use platform text preferences in typography and permit reflow instead of fixed-height truncation. Preserve user zoom on desktop and web.

## Acceptance · Linux · Android · Web

Compare body and header glyph measurements at 1.0, 1.3 and 2.0 after a live change and cold launch. Inspect every main surface, dialogs and long German text. Larger glyphs remain readable and actionable.
