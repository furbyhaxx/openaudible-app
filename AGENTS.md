# OpenAudible

Rust/Hobel audiobook player. `src/state*.rs` owns app state and sync, `src/player*.rs` playback, `src/views/` the UI. See `README.md` for builds and live tests.

## Development artifacts

- `.project/` — committed development artifacts, never in `docs/`. Load `dot-project` before writing, revising or deleting one. Keep only current or planned work. Delete superseded artifacts with `Artifact-*` trailers. Do not read deleted artifacts from history unless asked.
- Open work: read root and applicable nested `BACKLOG.md` pointers before editing, then the matching `.project/backlog/` entries. Live claims: project-scope `tasks`. Keep drift and TODOs out of AGENTS.md.
- Required before committing artifact or pointer changes: `just check-artifacts` (Python 3.11+).

## Owned dependencies on dev

- At the start of work on `dev`, run `bash scripts/owned-deps.sh` even if Git printed nothing. Install the hooks once per clone with `bash scripts/owned-deps.sh --install`.
- Compare each reported Cargo.lock revision with upstream `dev` (default branch if absent). Verify ancestry in the dependency checkout. Never downgrade or replace divergent history automatically. Report unavailable remotes and retry before release.
- For an update, catch up as soon as possible in a separate commit. Update all matching direct, build and patch pins and the lockfile together. Adapt callers, check `hobel check --pins-only`, and run affected tests. In read-only tasks report the update instead.
- Review the old-to-new commit range, changelog and examples before closing the update. Integrate required compatibility changes now. For useful optional features, load `dot-project`, add or update a `.project/backlog/` item and link it from `BACKLOG.md`. Record the upstream revision, user benefit, affected screen or code, and how to verify it.
- When planning work, review those items. Include relevant ones in the plan with acceptance checks or record why they remain deferred. Remove resolved entries and their pointers when shipped.
