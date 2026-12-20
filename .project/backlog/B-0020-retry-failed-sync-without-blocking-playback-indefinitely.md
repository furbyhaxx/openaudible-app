---
document:
  type: "backlog-item"
  id: "B-0020"
  title: "Retry failed sync without blocking playback indefinitely"
  description: "Audit S12, S13 — Progress and cross-device reconciliation"
  status: "open"
  revision: 1
  created_at: "2026-12-20T12:44:10+01:00"
  updated_at: "2026-12-20T12:44:10+01:00"
  created_by: "orchestrator"
  updated_by: "orchestrator"
  kind: "bug"
  priority: "P2"
  scope: ["src/api_native.rs", "src/api_web.rs", "src/state_network.rs", "src/state_progress.rs"]
  changelog:
    - revision: 1
      reason: "Carry the 0.1.15 audit into implementation and verification."
      changes: ["Recorded scope, evidence, actions and acceptance checks."]
---

# B-0020 · Retry failed sync without blocking playback indefinitely

[PLAN-0001 · 02 · Progress and cross-device reconciliation](../plans/0001-audit/plan.md#stage-02) · P2 · bug

## Evidence at 41c0f50

- **S12 · Source review (static; runtime effect unverified).** `src/state_progress.rs:275–305,337–345,412–418`, `src/state_network.rs:29–38,79,140–143`. Failed books are excluded until a connectivity change, restart or another action on that specific book. A recovering server on unchanged Wi-Fi, successful catalog refresh or re-enabled source does not retry the queue. Add bounded retries and wake pending saves on successful reconnect/refresh.

- **S13 · Source review (static; runtime effect unverified).** `src/state_progress.rs:313–345`, `src/api_native.rs:18`, `src/api_web.rs:40–61`. All progress GET errors, including expired authorization and malformed responses, are discarded; playback proceeds without explaining that the advertised cross-device check failed. Browser fetch also has no deadline, so the single global progress worker can block every subsequent server play. Bound checks and distinguish offline fallback from authentication/server failures.

## Resolution

Bound native and web checks. Separate offline, transient, unauthorized and invalid responses. Retry with bounded backoff, wake on successful refresh or re-enable and explain unchecked playback.

## Acceptance · Linux · Android · Web

Inject timeout, malformed JSON, 401 and 503 in turn. Restore the same Wi-Fi connection without a network event. Verify recovery, sign-in prompt where appropriate, no busy loop and one accepted final save.
