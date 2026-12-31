# Ansuz framework specification

Version 0.1.0 · 2026-12-11 · MIT

Ansuz is a Rust framework for one application that runs on desktop, web and terminal. It
follows the "constraints in the codebase, not in prose" approach: every rule below names the
mechanism that enforces it. Where nothing enforces a rule yet, the rule is listed under
[Not enforced yet](#8-not-enforced-yet) rather than stated as fact.

This document describes what the code does today. For the reasoning and the alternatives that were
rejected, read [`ansuz-proposal.md`](ansuz-proposal.md). For diagrams, read
[`architecture.md`](architecture.md).

The words MUST, MUST NOT and SHOULD are used as in RFC 2119.

## 1. Workspace

| Crate | Role | Depends on (Ansuz) | External dependencies |
| --- | --- | --- | --- |
| `ansuz-core` | Headless core: `App`, `Effect`, `Screen`, typestate, parity | none | none |
| `ansuz-ui` | Desktop and web adapter: capability guard, test harness, Dioxus `ScreenView` | `ansuz-core` | `dioxus` |
| `ansuz-tui` | Terminal renderer, ratatui drawing and key mapping for the `Screen` vocabulary | `ansuz-core` | `ratatui` |
| `ansuz-sync` | Opt-in offline queue, HLC clock, last-write-wins merge, transport seam | `ansuz-core` | none |
| `ansuz-backend` | Standalone service: Sentinel, access rules, `#[endpoint]`, Salvo guard | `ansuz-macros` | `salvo` |
| `ansuz-macros` | The `#[endpoint]` attribute (re-exported by `ansuz-backend`) | none | `syn`, `quote`, `proc-macro2` |
| `ansuz-config` | Layered typed configuration | none | `figment`, `serde` |
| `ansuz-data` | Optional data layer, migrations mandatory | none | `sea-orm`, `sea-orm-migration` |

Workspace facts: edition 2024, resolver 3, `rust-version = 1.98`, licence MIT.

Dependency rules, all checked by `cargo deny` (`deny.toml`) or by the verification command:

- `ansuz-ui` and `ansuz-tui` MUST NOT depend on `ansuz-backend`. The verification command runs
  `cargo tree -i ansuz-backend -p ansuz-ui -p ansuz-tui` and fails if either tree contains it.
- Only `ansuz-config` MAY depend on `figment`.
- Only `ansuz-data` MAY depend on `sea-orm`; `sea-orm-migration` is reachable only through
  `ansuz-data`; `sqlx` is reachable only through SeaORM's own crates. An app adds its own data crate
  to these wrapper lists, with a comment saying why.
- `ansuz-core` has no dependencies at all, so it cannot perform I/O or render anything.

## 2. Core (`ansuz-core`)

### 2.1 The `App` contract

An application implements `App`. The core owns state; shells (desktop, web, terminal) own I/O.

| Associated item | Bound | Meaning |
| --- | --- | --- |
| `Model` | `Debug` | State owned exclusively by the core |
| `Action` | `Debug + Clone + PartialEq + Eq` | Every user or system event; the feature map |
| `ViewModel` | `Debug + Clone + PartialEq + Eq` | What renderers consume |
| `CustomEffect` | `Debug + Clone + PartialEq + Eq` | Domain or sync effect payload; use `()` if none |

| Method | Signature | Rule |
| --- | --- | --- |
| `update` | `fn(&mut Model, Action) -> Vec<Effect<Action, CustomEffect>>` | Pure: no I/O, no clock, no threads. Side effects are returned as data |
| `view` | `fn(&Model, &RenderContext) -> ViewModel` | Pure projection |
| `screen` | `fn(&ViewModel) -> Screen<Action>` | Maps the view model onto the fixed vocabulary |

### 2.2 `Effect`

| Variant | Handled by | Meaning |
| --- | --- | --- |
| `Dispatch(A)` | The dispatch loop | Feed a follow-up action back into `update` |
| `ScheduleAfter { delay_ms, action }` | The shell | Dispatch `action` after a delay on the host timer |
| `PersistLocal { key, payload }` | The shell | Store a serialised snapshot locally, for offline support |
| `Custom(C)` | An opt-in shell extension | Domain effects and `ansuz-sync` effects |

`std::thread::sleep` is banned; return `ScheduleAfter` instead.

### 2.3 Time

`std::time::Instant::now` panics on `wasm32`, so it is banned. The shell supplies time as
`time::InstantMillis` (`from_millis`, `as_millis`, `saturating_duration_since`). The core never
reads a clock.

### 2.4 Action parity

`ActionCatalog::all_variants()` lists every action. Each target implements
`TargetActionBinding<A>`: `target_name()` and `binding_for(&A) -> &'static str` (a key, button id or
command id). `verify_action_parity::<A, Target>()` returns `Err(ParityError { target, action })` for
the first action whose binding is empty or whitespace-only.

Two layers catch an unhandled action: `clippy::wildcard_enum_match_arm` is denied workspace-wide, so
adding a variant breaks every `match` that lacks it at compile time; the parity function catches a
target that binds an action to nothing at test time.

### 2.4.1 Adding an action

1. Add the variant to the app's `Action` enum.
2. Add it to `ActionCatalog::all_variants`.
3. Compile: every `match` without it fails. Bind it in every target.
4. Run the parity test for each target.

### 2.5 Render and event typestate

`Signal<T>` can be read with `get_in_render(&RenderContext)` or `get_in_event(&EventContext)`, and
written only with `set(&mut EventContext, value)`. A write needs a mutable event context, so a
function that only holds a render context cannot write. See
[Not enforced yet](#8-not-enforced-yet): both contexts have public constructors.

### 2.6 `Screen` vocabulary

A fixed enum of five shapes. A standard screen is a `Screen` value, so it needs no per-screen
terminal code.

| Variant | Fields |
| --- | --- |
| `Form` | `title`, `fields: Vec<FormField { label, value }>`, `on_submit: A` |
| `List` | `title`, `items: Vec<ListItem { label, on_select: A }>`, `selected: usize` |
| `Table` | `title`, `headers: Vec<String>`, `rows: Vec<Vec<String>>` |
| `Confirm` | `title`, `prompt`, `on_confirm: A`, `on_cancel: A` |
| `Log` | `title`, `entries: Vec<String>` |

## 3. Targets

### 3.1 `ansuz-ui` (desktop and web)

- `CapabilityId::new("fs:read")` names a permission. `CapabilityManifest::deny_all()` starts empty;
  `.grant(id)` adds one; `.authorize(command, required)` returns
  `Err(CapabilityDeniedError { command, missing_capability })` unless granted. Nothing is allowed by
  default.
- `UiHarness<A: App>` drives an app in-process: `dispatch(action)` runs `update`, drains
  `Effect::Dispatch` follow-ups depth first (last pushed, first run), and returns the remaining
  `ScheduleAfter`, `PersistLocal` and `Custom` effects for the host. `view_model()` and
  `current_screen()` expose snapshots. No browser or webview is needed, so an agent can verify a
  change cheaply.
- `CapabilityDeniedError` implements `Display` and `Error`, so a Tauri command can return the
  denial as a string.
- `ScreenView<A>` is a Dioxus component that renders any `Screen<A>` and reports the user's choice
  through `on_action: EventHandler<A>`. The same component serves the web SPA and the desktop
  webview, so a standard screen needs no per-screen markup. A form's fields render read-only: the
  `Screen` vocabulary has no field-edit action, so an app that needs editable inputs writes its own
  component for that screen. Rendering is tested through Dioxus SSR; clicks are not.
- Tauri wiring is a pattern, not a dependency. In each Tauri command, call
  `manifest.authorize("command_name", CAPABILITY).map_err(|e| e.to_string())?` before doing work;
  Tauri's own capability files stay the compile-time layer. The Tauri crate is not part of this
  workspace because it needs the platform WebView libraries, which the build VM does not have.

### 3.2 `ansuz-tui` (terminal)

- `render_screen(&Screen<A>, width) -> TerminalFrame { width, lines }` interprets any `Screen`
  deterministically. `TerminalFrame::to_snapshot()` joins the lines with `\n` for snapshot tests.
- Frame shapes: headers are `=== [Form] Title ===`, `=== [List] Title ===`, and so on; a list marks
  the selected row with `>`; a form ends with `[Enter: Submit]`; a confirm ends with
  `[y: Confirm] [n: Cancel]`; log lines are numbered `001:`.
- Override: a screen outside the vocabulary implements `CustomTuiOverride<VM>`
  (`ceiling_reason`, `render_custom`). `render_custom_override` returns
  `Err(MissingCeilingReasonError)` unless the reason starts with `NAMED_CEILING_PREFIX`
  (`ansuz: generic Screen vocabulary covers forms/lists/tables; custom layouts need a manual ansuz-tui view`).
  The override stays visible in review instead of becoming the norm.
- `render_screen` hard-wraps any line longer than `width` characters (width 0 disables wrapping).
  It counts `char`s, not display cells, so wide glyphs can overflow.
- `draw(frame, &TerminalFrame)` paints a rendered frame into a ratatui `Frame`; `draw_screen(frame,
  &Screen)` renders at the frame's width first. A ratatui `TestBackend` test asserts the buffer.
- `action_for_key(&Screen, KeyCode) -> Option<A>` maps a key to the action the screen declares:
  Enter submits a form or activates the selected list row; `y` and `n` answer a confirm; tables and
  logs take no keys. The app owns the terminal event loop.

## 4. Backend (`ansuz-backend`)

### 4.1 Sentinel

Every endpoint names the capabilities it needs; the service refuses to boot if any is missing.

```rust
ServiceBuilder::new()
    .provide::<DatabasePool>()
    .register_endpoint(EndpointDescriptor {
        method: "POST",
        path: "/v1/orders",
        access: Access::Requires("orders:write"),
        required_capabilities: vec![ServiceCapability::of::<DatabasePool>()],
    })
    .build()?; // Err(SentinelBootError { method, path, missing_capability })
```

`build()` returns a `VerifiedService`. There is no other way to obtain one.

### 4.2 Access

`EndpointDescriptor.access` is required and has no default:

| Value | Meaning |
| --- | --- |
| `Access::Public` | Reachable without a permission; chosen on purpose |
| `Access::Requires("resource:action")` | The caller must hold that permission |

An endpoint that declares neither does not compile.

`VerifiedService::authorize(method, path, granted: &[&str])` matches on the route template as
registered, not the concrete URL:

| Situation | Result |
| --- | --- |
| No endpoint with that method and path | `Err(AccessError::UnknownEndpoint)` |
| `Public` | `Ok(())` |
| `Requires(p)` and `p` is in `granted` | `Ok(())` |
| `Requires(p)` and `p` is not granted | `Err(AccessError::MissingPermission(p))` |

### 4.3 `#[endpoint]`

`#[endpoint(...)]` (from `ansuz-macros`, re-exported as `ansuz_backend::endpoint`) generates the
descriptor so nobody writes it by hand:

```rust
use ansuz_backend::endpoint;

#[endpoint(method = "POST", path = "/v1/orders", requires = "orders:write",
           capabilities(DatabasePool))]
async fn create_order() { /* handler body */ }

// Generated beside it, with the handler's visibility:
// fn create_order_endpoint() -> EndpointDescriptor
```

The macro fails the build, with a message that names the fix, when:

| Mistake | Error says |
| --- | --- |
| Neither `public` nor `requires` | the endpoint must declare its access |
| Both `public` and `requires` | choose one, not both |
| Permission not shaped `resource:action` | write it as `"resource:action"` |
| `method` missing, not upper case, or not a standard verb | method must be one of GET, POST, PUT, PATCH, DELETE, HEAD, OPTIONS |
| `path` missing or not starting with `/` | path must start with `/` |
| Unknown argument, or applied to a non-function | unknown argument; expected method, path, public, requires or capabilities(..) |

This is a single macro instead of separate `#[requires]` and `#[public]` attributes because a
standalone attribute cannot detect an endpoint that has none.

### 4.4 Request matching and the Salvo guard

`VerifiedService::authorize_request(method, concrete_path, granted)` matches a real URL against the
registered templates: `{name}` matches one segment, a trailing `{*name}` matches the rest, and a
literal route beats a template (`/v1/orders/new` is not swallowed by `/v1/orders/{id}`).

`guard::AccessGuard` is a Salvo hoop that applies it to every request:

```rust
Router::new()
    .hoop(login)                          // your auth: depot.insert_typed(Granted(vec![..]))
    .hoop(AccessGuard::new(verified))
    .push(routes)
```

| Request | Response |
| --- | --- |
| Public endpoint | passes |
| Required permission is in `Granted` | passes |
| Permission missing, or `Granted` never injected | `403 Forbidden`, body `forbidden` |
| Route exists in Salvo but was not registered with Ansuz | `403 Forbidden` |
| No route in Salvo at all | `404` from Salvo |

The response never names the missing permission. OpenAPI generation is Salvo's own `#[endpoint]`;
stacking it with Ansuz's is not tested.

## 5. Data (`ansuz-data`)

```rust
let db = ansuz_data::connect_and_migrate::<Migrator>("sqlite://app.db?mode=rwc").await?;
let rows = Note::find().all(db.conn()).await?;
```

- `connect_and_migrate::<M: MigratorTrait>(url)` connects, applies every pending migration of `M`,
  and only then returns a `Db`. A failed migration returns `Err(DbErr)` and no `Db`.
- `Db::conn()` returns the SeaORM connection to pass to entity queries.
- The URL scheme selects the backend (`sqlite://`, `postgres://`). Cargo features select which
  drivers are compiled: `sqlite` (default) and `postgres`.
- `DbErr` and `MigratorTrait` are re-exported.
- A Postgres test runs with `--features postgres` when `ANSUZ_TEST_POSTGRES_URL` is set; it was
  verified against a throwaway Postgres 16 container.
- Migrations are mandatory: there is no constructor that skips them.

## 6. Configuration (`ansuz-config`)

`load::<T>(file, overrides) -> Result<T, ConfigError>` builds one typed struct from three layers,
later layers winning:

1. `Ansuz.toml` (or the path given); a missing file is skipped.
2. Environment variables prefixed `ANSUZ_`; `__` separates nesting (`ANSUZ_DB__URL` sets `db.url`).
3. `overrides`: any `Serialize` value, typically CLI flags. Give optional fields
   `#[serde(skip_serializing_if = "Option::is_none")]` so an unset flag does not overwrite a lower
   layer.

A missing or mistyped value fails at startup with a message naming the key. figment spells an
env-sourced key as the variable does (`PORT`). `ConfigError` is `figment::Error`.
`std::env::set_var` is banned in `clippy.toml`.

## 7. Sync (`ansuz-sync`)

Opt-in. An app that never needs sync never depends on this crate.

| Type | Behaviour |
| --- | --- |
| `HlcTimestamp { wall_millis, logical_counter, node_id }` | Ordered by those fields in that order, so ties break deterministically |
| `HlcClock` | `tick(now)` issues a timestamp for a local event; `observe(&remote, now)` issues one that sorts after the remote timestamp and all local history. Both stay monotonic when host time stalls or goes backwards |
| `LwwRegister<T>` | `merge(value, timestamp)` keeps the higher timestamp and returns whether it changed; order-independent and idempotent |
| `OfflineQueue<Op>` | `enqueue` returns a sequence id starting at 1; `acknowledge_through(id)` drops everything up to `id`; `pending()` is FIFO |
| `Transport<Op>` | The app implements `send(&[QueuedMutation<Op>]) -> Result<u64, Error>`, returning the highest sequence id the server accepted. The framework ships no network client |
| `OfflineQueue::flush` | Sends everything pending, drops what the server accepted, keeps all of it on error |
| `SyncEffect<Op>` | The `Effect::Custom` payload: `Enqueue { operation, timestamp }` or `Flush`; the shell passes it to `OfflineQueue::handle` |
| `snapshot` / `restore` | Text snapshot for `Effect::PersistLocal`; the app supplies `encode` and `decode` for its operations. `restore` returns `SnapshotError { line }` naming the first malformed line |

## 8. Not enforced yet

These are stated here so nothing in the docs claims more than the tooling checks.

- Slice indexing. `clippy::indexing_slicing` is not enabled.
- The render and event contexts are protected by a Clippy ban, not by the type system: any code
  that allows `clippy::disallowed_methods` can still create one.
- `cargo-deny` advisories are not part of the verification command.
- The coverage gate measures the workspace total, not each crate or file, and the lines of the
  tests themselves count toward it (stable Rust cannot exclude `#[cfg(test)]` bodies). Add
  `--fail-under-file-lines 90` for a per-file floor.
- Ansuz cannot force an app to run the gate. An app is bound once it calls the shared workflow and
  marks the check required in branch protection.
- Tauri is documented as a pattern but not built here (the build VM has no WebView libraries), and
  Dioxus rendering is tested through SSR only, not in a browser or webview.
- `ansuz-sync` has no network transport and no storage backend; the app supplies both.
- Stacking Salvo's OpenAPI `#[endpoint]` with Ansuz's has not been tested.
- Miri, `cargo-mutants` and `cargo-semver-checks` are not run.

## 9. Guardrails

### 9.1 Verification command

```sh
cargo fmt --check \
  && cargo clippy --workspace --all-targets -- -D warnings \
  && cargo test --workspace \
  && cargo llvm-cov --workspace --fail-under-lines 90 \
  && cargo deny --exclude ansuz-backend check bans licenses sources \
  && ! cargo tree -i ansuz-backend -p ansuz-ui -p ansuz-tui 2>/dev/null | grep -q ansuz-backend
```

### 9.2 Compiler and Clippy lints (`Cargo.toml`)

| Level | Lint |
| --- | --- |
| rust, forbid | `unsafe_code` |
| rust, deny | `missing_docs`, `unreachable_pub`, `unused_qualifications`, `missing_debug_implementations` |
| clippy groups, deny | `all`, `correctness`, `suspicious`, `complexity`, `perf`, `style` |
| clippy group, warn | `pedantic` (warnings are errors under `-D warnings`) |
| clippy, deny | `wildcard_enum_match_arm`, `unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`, `dbg_macro`, `allow_attributes_without_reason`, `undocumented_unsafe_blocks` |

Every `#[allow(...)]` MUST carry `reason = "..."`.

### 9.3 Banned APIs (`clippy.toml`)

Each ban's message names the replacement.

| Banned | Replacement |
| --- | --- |
| `std::time::Instant::now` | `ansuz_core::time::InstantMillis`, supplied by the shell |
| `std::env::set_var` | `ansuz_config::load`, then pass the typed struct |
| `std::thread::sleep` | return `Effect::ScheduleAfter` from `update` |
| `std::sync::Mutex` | state in the `Model`, mutated through actions |
| `std::dbg` | structured tracing, or inspect the `ViewModel` in a test |
| `RenderContext::new`, `EventContext::new` | receive the context as a parameter; only shells create one |
| `sea_orm::DatabaseConnection` (type) | hold an `ansuz_data::Db` and pass `db.conn()` |

The context and connection bans are lifted by a reasoned `#![allow]` in `ansuz-core`, `ansuz-ui`
and `ansuz-data` respectively.

### 9.4 Dependency rules (`deny.toml`)

Licences allowed: MIT, Apache-2.0, Unicode-3.0, ISC, Zlib, BSD-3-Clause, CDLA-Permissive-2.0.
Unknown registries and git sources are denied; wildcard version requirements are denied.

### 9.5 Rule to mechanism

| Rule | Mechanism | Where |
| --- | --- | --- |
| No unsafe code | `unsafe_code = "forbid"` | `Cargo.toml` |
| No panicking shortcuts | `unwrap_used`, `expect_used`, `panic`, `todo` | `Cargo.toml` |
| Every action is handled by every target | `wildcard_enum_match_arm` plus `verify_action_parity` | `Cargo.toml`, `ansuz-core` |
| No signal write while rendering | `Signal::set` needs `&mut EventContext` | `ansuz-core` |
| UI crates cannot reach the backend | `cargo deny` ban plus `cargo tree` check | `deny.toml`, verification command |
| UI crates cannot reach the database driver | `cargo deny` wrapper list | `deny.toml` |
| Configuration has one door | `figment` wrapper list, `set_var` ban | `deny.toml`, `clippy.toml` |
| Migrations always run | `Db` obtainable only from `connect_and_migrate` | `ansuz-data` |
| Every endpoint declares access | Required `access` field; `#[endpoint]` refuses a missing one | `ansuz-backend`, `ansuz-macros` |
| Only shells create render and event contexts | `disallowed-methods` ban | `clippy.toml` |
| Code holds a migrated `Db`, not a raw connection | `disallowed-types` ban | `clippy.toml` |
| Requests to unregistered routes are denied | `AccessGuard` | `ansuz-backend` |
| Unknown routes are denied | `authorize` returns `UnknownEndpoint` | `ansuz-backend` |
| Missing capability aborts boot | Sentinel check in `build()` | `ansuz-backend` |
| UI commands are deny by default | `CapabilityManifest::deny_all` | `ansuz-ui` |
| Custom terminal screens are visible | Named-ceiling reason checked at render | `ansuz-tui` |
| Documented public API | `missing_docs`, `unreachable_pub` | `Cargo.toml` |
| Unit tests cover at least 90% of lines | `cargo llvm-cov --fail-under-lines 90` (alias `cargo cov`), shared CI workflow | `.cargo/config.toml`, `.github/workflows/ansuz-check.yml` |

## 10. Coverage gate

Unit tests MUST cover at least 90% of lines, in the framework and in every app built on it.

- Measure: `cargo llvm-cov --workspace --fail-under-lines 90`, aliased as `cargo cov` in
  `.cargo/config.toml`. The command exits non-zero below the threshold, which fails the build.
- Framework result: 98.8% of lines (16 of 1,376 missed); every file is at 89% or above.
- Apps adopt the same gate by calling the shared workflow:

  ```yaml
  jobs:
    check:
      uses: ragubaran/ansuz/.github/workflows/ansuz-check.yml@main
  ```

  The threshold is fixed inside that workflow and is not an input, so a calling app cannot lower it.
  The workflow also runs fmt, clippy, the tests and `cargo deny` (the app's own `deny.toml`, if any).
  Mark the check required in branch protection.
- No exclusions are configured. New code ships with its unit tests in the same change.

The limits of this gate are listed in [Not enforced yet](#8-not-enforced-yet).

## 11. Extending the framework

| To add | Do this | Checked by |
| --- | --- | --- |
| An action | Steps in 2.4.1 | Compiler, parity test |
| A standard screen | Build a `Screen` value in `App::screen` | `render_screen` snapshot test |
| A custom terminal screen | Implement `CustomTuiOverride` with the named-ceiling reason | `render_custom_override` |
| A backend endpoint | Write `#[endpoint(method, path, public or requires, capabilities(..))]` on the handler, then register `<name>_endpoint()` | Macro errors, required field, Sentinel |
| A database table | Add a migration to the app's `Migrator` | `connect_and_migrate` |
| A config value | Add a field to the app's typed config struct | `load` fails naming the key |
| A crate that uses SeaORM | Add it to the `sea-orm` wrapper list in `deny.toml` with a reason | `cargo deny` |
| A new banned API | Add it to `clippy.toml` with the replacement in the message | Clippy |
| Any new code | Add unit tests in the same change | `cargo cov` fails under 90% |
