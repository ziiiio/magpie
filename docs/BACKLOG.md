# BACKLOG.md

Out-of-scope discoveries filed by agents (see CLAUDE.md "Scope discipline").
One bullet per item: what was found, where, and why it was out of scope.

- Decide the project license before first public release (README.md says TBD;
  `workspace.package.license` is deliberately unset and all crates are
  `publish = false` until decided). Found while scaffolding task 0.1.
- Add coverage measurement (cargo-llvm-cov or tarpaulin) to CI so the Phase 1
  exit criterion "magpie-core line coverage ≥ 90 %" is verified, not assumed.
  Found while closing Phase 1 (task 1.6); no coverage tooling was available in
  the build environment.
- v1 server trusts client-validated event logs on ingest (no server-side
  replay validation) and uses a single shared bearer token from MAGPIE_TOKEN.
  Revisit both before any multi-tenant exposure (ADR 0005; found in task 4.1).
- Snapshot compaction runs lazily inside the bootstrap endpoint
  (`magpie-server::snapshot::ensure_current`), so the first bootstrap after a
  10k-event stretch pays the fold. Move it to a background job triggered at
  ingest once there is a job runner. Found in task 4.3.
