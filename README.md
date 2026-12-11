# Ansuz

A Rust framework for one application that runs on desktop, web and terminal. One headless core
holds all state and logic; each target renders the same view model. Rules live in the compiler,
Clippy and `cargo-deny`, not in prose, so an AI agent that breaks one gets an error that names the fix.

**Status: early (0.1.0).** The core, capability guard, terminal renderer, backend access rules,
configuration, data layer and sync primitives exist and pass their checks. Tauri, Dioxus, ratatui
drawing and Salvo are not wired in yet. See the status table in the proposal.

| Crate | Role |
| --- | --- |
| `ansuz-core` | Headless core: `App`, `Effect`, `Screen`, action parity |
| `ansuz-ui` | Desktop and web adapter: deny-by-default capabilities, test harness |
| `ansuz-tui` | Terminal renderer for the fixed `Screen` vocabulary |
| `ansuz-backend` | Standalone service primitives: boot-time Sentinel, required endpoint access |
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
  && cargo deny --exclude ansuz-backend check bans licenses sources \
  && ! cargo tree -i ansuz-backend -p ansuz-ui -p ansuz-tui 2>/dev/null | grep -q ansuz-backend
```

Requires Rust 1.98 and [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny).

## Licence

[MIT](LICENSE)
