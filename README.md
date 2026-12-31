# Ansuz

A Rust framework for one application that runs on desktop, web and terminal. One headless core
holds all state and logic; each target renders the same view model. Rules live in the compiler,
Clippy and `cargo-deny`, not in prose, so an AI agent that breaks one gets an error that names the fix.

**Status: early (0.1.0).** Every crate is built and passes its checks, including 90%+ line
coverage. The Tauri shell is documented as a pattern but not built here, and Dioxus rendering is
tested through SSR only. See the status table in the proposal.

| Crate | Role |
| --- | --- |
| `ansuz-core` | Headless core: `App`, `Effect`, `Screen`, action parity |
| `ansuz-ui` | Desktop and web adapter: deny-by-default capabilities, test harness, Dioxus `ScreenView` |
| `ansuz-tui` | Terminal renderer, ratatui drawing and key mapping for the fixed `Screen` vocabulary |
| `ansuz-backend` | Standalone service: boot-time Sentinel, required endpoint access, Salvo guard |
| `ansuz-macros` | The `#[endpoint]` attribute: an endpoint must declare `public` or `requires` |
| `ansuz-config` | Layered typed config: `Ansuz.toml`, `ANSUZ_*`, flags |
| `ansuz-data` | Optional SeaORM data layer, migrations mandatory |
| `ansuz-sync` | Opt-in offline queue and last-write-wins merge |

## Docs

- [Proposal](docs/ansuz-proposal.md): why, alternatives considered, decisions, status
- [Specification](docs/specification.md): what each crate promises and which tool enforces it
- [Architecture](docs/architecture.md): schematics

## Check everything

```sh
cargo fmt --check \
  && cargo clippy --workspace --all-targets -- -D warnings \
  && cargo test --workspace \
  && cargo llvm-cov --workspace --fail-under-lines 90 \
  && cargo deny --exclude ansuz-backend check bans licenses sources \
  && ! cargo tree -i ansuz-backend -p ansuz-ui -p ansuz-tui 2>/dev/null | grep -q ansuz-backend
```

Requires Rust 1.98, [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny) and
[`cargo-llvm-cov`](https://github.com/taiki-e/cargo-llvm-cov). `cargo cov` runs just the coverage gate.

## Coverage is mandatory

Unit tests must cover at least 90% of lines, in the framework and in every app built on it. Apps get
the same gate by calling the shared CI workflow, whose threshold they cannot lower:

```yaml
jobs:
  check:
    uses: ragubaran/ansuz/.github/workflows/ansuz-check.yml@main
```

Mark the check required in branch protection so a failing gate blocks the merge.

## Licence

[MIT](LICENSE)
