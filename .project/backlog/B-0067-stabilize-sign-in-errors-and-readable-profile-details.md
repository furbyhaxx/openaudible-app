---
document:
  type: "backlog-item"
  id: "B-0067"
  title: "Stabilize sign-in errors and readable Profile details"
  description: "Audit D-21, D-18 — Player and navigation layout"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/views/onboarding.rs", "src/views/settings.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0067 · Stabilize sign-in errors and readable Profile details

[PLAN-0001 · 08 · Player and navigation layout](../plans/0001-audit/plan.md#stage-08) · P2 · bug

## Evidence at 41c0f50

- **D-21 · Linux run.** `src/views/onboarding.rs:269-357`: the submit button moved from about y=441 to y=495 on validation failure at 390×844. The previous error remained while editing until resubmission. Wrong URL and wrong password produced distinct messages.
  Additional evidence: [phone-03-wrong-url](../plans/0001-audit/evidence/phone-03-wrong-url.webp), [phone-06-wrong-pass-result](../plans/0001-audit/evidence/phone-06-wrong-pass-result.webp).

- **D-18 · Linux run.** `src/views/settings.rs:444-470,621-654`: at 390 wide the cache limit broke between 1.0 and GB and the source address was truncated with no way to see the rest. Also observed “0 in Nächste Titel” (`phone-84-dark.png`).
  Additional evidence: [resize-390-profile](../plans/0001-audit/evidence/resize-390-profile.webp).

## Resolution

Keep submit reachable as validation changes, clear stale errors on edit and allow inspection of full server details. Keep storage amounts with their units.

## Acceptance · Linux · Android · Web

Alternate invalid URL and credentials, edit with the keyboard open and retry. Test a long server URL and multi-unit totals in English and German. No stale error, inaccessible address or detached unit.
