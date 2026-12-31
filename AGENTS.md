# AGENTS.md — Ansuz Workspace Rules

Prose is the last resort. Every invariant in this workspace is enforced by compiler lints, Clippy bans, or dependency checks:

1. **Verification command** (run before any commit/PR):
   ```sh
   cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo llvm-cov --workspace --fail-under-lines 90 && cargo deny --exclude ansuz-backend check bans licenses sources && ! cargo tree -i ansuz-backend -p ansuz-ui -p ansuz-tui 2>/dev/null | grep -q ansuz-backend
   ```
2. **Architecture boundaries**:
   - `crates/ansuz-core`: Pure headless state (`Model`, `Action`, `Effect`, `Screen`, `ViewModel`). Zero renderer or I/O dependencies.
   - `crates/ansuz-tui`: Terminal view layer over `ansuz-core`. Must bind every `Action` variant without wildcard match arms.
   - `crates/ansuz-ui`: Desktop/Web view layer over `ansuz-core`. Must bind every `Action` variant without wildcard match arms.
   - `crates/ansuz-config`: the only crate allowed to depend on `figment`. Read configuration with `ansuz_config::load`, never `std::env::set_var`.
   - `crates/ansuz-data`: the only crate allowed to depend on `sea-orm`; get a `Db` only through `connect_and_migrate`. An app's own data crate is added to the `deny.toml` wrapper lists.
   - `crates/ansuz-backend`: declare endpoints with `#[endpoint(method, path, public | requires = "resource:action")]`; every `EndpointDescriptor` must set `access`.
   - Only shell crates create `RenderContext` or `EventContext`; app code receives them as parameters. Hold an `ansuz_data::Db`, never a raw `sea_orm::DatabaseConnection`.
3. **Coverage is mandatory**: unit tests cover at least 90% of lines (`cargo cov`). New code ships with its tests; the gate fails the build otherwise.
4. **Banned footguns** (`Cargo.toml` + `clippy.toml`):
   - `unsafe_code = "forbid"` workspace-wide.
   - No `unwrap()`, `expect()`, `panic!()`, `todo!()`, or `dbg!()`.
   - No wildcard enum matches (`_ =>`) on `Action` or `Screen`.
   - Every `#[allow(...)]` attribute requires `reason = "..."`.
   - If a custom terminal screen must step outside the `ansuz_core::Screen` vocabulary, annotate it with `// ansuz: generic Screen vocabulary covers forms/lists/tables; custom layouts need a manual ansuz-tui view`.
