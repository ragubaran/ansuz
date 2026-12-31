# Ansuz: Proposal for an Agent-Ready Rust Framework (Desktop + Web)

Nov 22, 2026 · @Ragu · Status: Draft

## Summary

Ansuz is a proposed Rust framework for building one app that runs on desktop, in the browser, and in the terminal. Its guardrails are built in, so AI agents write correct code by default. It follows Dune, the framework behind Grok's desktop app, which its authors call "Next.js for Electron."

Ansuz's value is its constraints, not a new renderer. It builds on existing Rust crates and adds conventions, a strict lint baseline, banned footguns, and verification tools an agent can run itself.

**Terminal changes the shape.** Desktop and web can share one HTML/CSS UI through a webview. A terminal cannot render HTML. Dioxus, the strongest desktop-plus-web candidate, has no terminal renderer; its repo uses ratatui only for its own `dx` CLI (`packages/dx/Cargo.toml`). So Ansuz shares the app's state, actions and logic across all three targets, and each target gets its own view layer.

**Why:** agents copy whatever the codebase shows them. Suppose wrong code is hard to write, and the build fails with a message naming the real fix. Then agents can ship many pull requests while review stays cheap. The talk behind this proposal reports 11,000 PRs in one month with a revert rate near 0.5%.

## Goals, non-goals, anti-goals

Ansuz succeeds when an agent with no project context can open a PR that passes every check and is safe to merge without deep human review.

**Goals**

- One codebase that ships as a desktop app (macOS, Windows, Linux), a web app, and a terminal app.
- Footguns are banned or wrapped at the API level, so the right thing is the default.
- Every rule is enforced by a check that fails CI with a message naming the root-cause fix.
- Agents can verify their own work: launch the app, drive the UI, take screenshots, run checks.
- A fixed project layout, so agents find things without asking.

**Non-goals**

- A new renderer or GPU UI toolkit.
- A new HTTP server or async runtime.
- Mobile in the first version (see Open questions).
- Supporting every architecture style. Ansuz picks one.

**Anti-goals**: these mean failure even if the code works.

- A rule that lives only in AGENTS.md or a comment.
- Silencing a lint without a written reason.
- Performance that slowly degrades as PR volume grows.
- Macro magic whose errors point inside framework internals instead of at the user's code.

## Lessons from Dune

Ansuz takes the talk's core rule: every time a human corrects an agent, the fix becomes a deterministic check or an API change, never another line of prose.

| Lesson | What Dune does | What Ansuz does |
| --- | --- | --- |
| Ban APIs that need nuance | `useEffect` banned in product code, allowed only inside Dune | Raw effects, unscoped task spawning and blocking calls in async code are banned in app code. Ansuz exposes narrower APIs instead. |
| Folders carry context | `electron/main` and `electron/renderer` cannot import each other; enforced by lint and a dependency-graph check | Client and server or native code live in separate crates. A dependency rule fails the build if the client crate pulls in server code. |
| Errors name the root cause | Lint messages tell the agent the real fix, not how to silence the lint | Every banned method or type carries a written reason in `clippy.toml`. Custom lints cover the rest. |
| Ban most comments | About 99% of comments banned; they go stale and excuse hacks | Doc comments on public APIs only. Every `#[allow]` must carry a `reason`. |
| Review the evidence, not the diff | Videos, screenshots, diagrams, a feature map | A Ansuz CLI launches the app, drives it, and saves screenshots and logs for the PR. |
| Verify more than you test | TLA+ for multi-device flows, Lean for algorithms, property-based UI tests | Property tests and fuzzing by default; TLA+ for sync and state flows where it pays. |
| Prose last | Rules, skills and AGENTS.md are the thinnest layer | AGENTS.md stays short and points at the checks, not the other way round. |
| Fix the inner loop first | Automating a sloppy loop produces more slop | Guardrails and verification ship before any agent-orchestration features. |

## Landscape

Five repos, read in full by one agent each and fact-checked by a second, cite file paths and line numbers throughout.

They split into three layers that compose rather than compete. **Tauri** is the desktop/mobile shell: a Rust core driving the OS webview, with every call from JavaScript to Rust gated by a deny-by-default permission system resolved at compile time. **Dioxus** is the UI framework, targeting Tauri's desktop runtime as one of several backends (web, desktop, mobile, and more). **Rocket, warp and salvo** are three independent HTTP server frameworks with no UI or desktop concern at all. Dioxus also ships its own built-in server functions (`#[server]`), which compete with standing up a separate HTTP server for in-app calls.

|  | Tauri | Rocket 0.6-rc | warp | salvo | Dioxus |
| --- | --- | --- | --- | --- | --- |
| **Purpose** | Desktop/mobile shell + IPC | HTTP server | HTTP server | HTTP server | UI framework (multi-target) |
| **Maturity** | 2.12.7, stable, CI across Windows/Linux/macOS/iOS/Android, two external security audits | 0.6.0-rc.1, single maintainer, open known issues in the RC itself | v0.4.4, declining — TLS removed but 445 dead lines left in the tree, no pinned minimum Rust version | 1.2.1, seven releases in under two months, SHA-pinned CI | 0.8.0-alpha.3 (pre-1.0), about 101 workspace crates, most actively committed of the five |
| **API design** | Deny-by-default permissions, resolved at compile time | Boot-time "Sentinel" check aborts startup if a handler's required capability isn't registered — the strongest single idea found | Sealed `Filter` trait, type-level composition | One `Handler` trait; its OpenAPI spec is generated from the same function signature used at runtime | `use_effect` has no dependency array to forget — a direct, shipped fix for the exact footgun the talk names |
| **Static checks** | Clippy on 3 lints only, no `clippy.toml` or `deny.toml` | No Clippy in CI at all; formatting turned off repo-wide | A couple of compiler lints, no Clippy config | About 37 Clippy lints listed, but CI only enforces 3 of them | Full `clippy -D warnings` across every feature and target — the strongest of the five |
| **Verification** | Mock runtime, snapshot tests, 10,000-case property tests, an end-to-end driver still labeled pre-alpha | Its differential fuzz target is only compiled in CI, never run | No fuzzing or property testing at all | 9 fuzz targets that actually run on a schedule — the only one of the three servers that does | A custom differential fuzzer exists but isn't wired into CI; has real browser end-to-end tests |
| **Docs for agents** | No AGENTS.md; its contributing guide has an explicit AI-PR policy | No AGENTS.md | Minimal, some stale links | No AGENTS.md | The only one of the five with an AGENTS.md, pointing at its own architecture notes |
| **Top footguns** | A command can bypass the permission system if the app skips declaring its manifest | A boot-time check can be bypassed through a different state-access path; some builder calls panic instead of returning an error | A core combinator doesn't fully reset request state, a real bug | Its per-request store is keyed by string and silently loses type information | A non-signal value captured in an effect still needs manual re-tracking; a hook called in the wrong place is a runtime panic, not a compile error |

## Approaches considered

**Backend, head-to-head.** Salvo wins on evidence: it's the only one of the three that bans `unsafe` workspace-wide, is the only one whose fuzzing actually runs on a schedule instead of merely compiling, and derives its OpenAPI spec from the same code path that serves requests — turning documentation into a checked artifact instead of prose. Its gap is that its own CI enforces only 3 of about 37 listed lints; that's a config fix, not an architecture problem.

**Gap found after this decision: axum was never in scope.** The original comparison studied only Rocket, warp and Salvo. axum sits at 614M crates.io downloads against Salvo's 13.5M — about 45× — and was never run through the same evidence-based lint/CI/fuzzing check the other three got. That gap stays open until `ansuz-backend` is actually built (see Roadmap); Salvo remains the standing decision on the evidence gathered so far, not by default.

**HTTP/2 and gRPC, checked directly against current docs:** Salvo has HTTP/2 on by default, plus HTTP/3 as an opt-in feature; axum needs its `http2` feature flag turned on, plus a second crate (`axum-server` 0.9.2) for real TLS+ALPN termination. Neither speaks gRPC itself — that always means running `tonic` (0.14.9, 487M downloads). Salvo has no documented tonic interop at all, so gRPC on Salvo means a fully separate service and port. axum ships the building blocks for serving gRPC and REST on one port (`tonic`'s `router` feature, on by default), but no official example proves that combination actually works — don't build against it unverified. **Net: plan for `tonic` as its own service and port regardless of which backend wins**, not a same-port merge.

Rocket's Sentinel mechanism — a boot-time check across every handler that aborts startup if a required capability isn't registered — is the single best API-design idea found in any of the five repos, and the clearest existing example of "categorically eliminate the footgun" applied to a web server. It's rejected as a dependency because its project runs no Clippy in CI and has formatting turned off entirely, and it has one maintainer.

warp is rejected: declining maintenance, dead code left in the tree, no pinned minimum Rust version, and a confirmed live bug in a core combinator that fuzzing would likely have caught, since it has none.

**Decision:** adopt Salvo's architecture for any standalone backend service, and port Rocket's Sentinel idea on top of it as a general boot-time capability check. Do not depend on warp; its sealed-trait design is worth studying, not using.

**Desktop/web shell.** Tauri is the only option studied with a working, compile-time-resolved, deny-by-default permission system for every call crossing from the UI into Rust — rebuilding that from the raw webview libraries underneath it would mean redoing already-verified work for no benefit. Dioxus is the only UI framework here with a shipped fix for the talk's headline footgun (`use_effect` with no dependency array to forget), and it already has an AGENTS.md to build on. Leptos and Yew were out of scope for this research and aren't claimed to be worse — that's a gap, not a verdict.

**Decision:** Tauri 2.x as the desktop/mobile shell, Dioxus as the UI layer inside it.

**In-app calls.** Dioxus's own `#[server]` functions are preferred over standing up a separate Salvo service, unless something must run headless and reachable without a Dioxus client running — a license server or telemetry sink, for instance. Salvo is the fallback for exactly that case.

**Typed client, generated not hand-written.** If an Ansuz service ever calls another Ansuz service's HTTP API, use `progenitor` (0.17.0, 7.0M downloads, actively maintained by Oxide Computer) to generate the typed client from the API's OpenAPI spec — and Salvo already emits that spec from the same `#[endpoint]` signature that serves the request (confirmed in Landscape above), so the client stays in sync automatically with no hand-written duplicate. Skip `feignhttp` (the direct Feign-style annotation crate): real, but only 35.7K downloads, too small a community to depend on.

**What the fact-checkers corrected, because it matters here:** Rocket's own documentation claims a compile-time guarantee for `#[rocket::main]` that the actual generated code only delivers as a suppressible warning — a real doc/code mismatch inside one of the projects whose docs we'd otherwise take at face value. That's the clearest evidence for the guardrail principle itself: prose claims what a lint or macro doesn't actually enforce, and only the agent who reads the source finds out. Salvo's dependency-audit step is non-blocking by design, so turning it on is a day-one task, not something inherited for free.

## Proposed architecture

**Core and views split, Crux-shaped.** A headless core holds all state and logic: an `Action` enum, a `Model`, `update(Action) -> Effects`, and `view(&Model) -> ViewModel`. No UI code lives in the core. Each target renders the same `ViewModel` through its own view layer and emits `Action`s back. This is not hypothetical — the Crux project ships `tui` (ratatui), `web-dioxus` and `tauri` shells side by side over one shared core in its own example.

**Why not one UI tree for all three targets.** Dioxus tried this. It shipped a terminal renderer (`dioxus-tui`, "rink") that walked the same component tree used for desktop and web and mapped it onto ratatui through a layout engine. It was pulled from the main repo in March 2024 (PR #2084) and is still marked dead: "deprecated but may be revisited once the new version of Blitz is more stable." One other crate attempting the same idea today (`tui-lipan`) has one developer and 7 stars. A component written against HTML/CSS does not degrade safely onto terminal cells, so Ansuz keeps one core and lets each target render it on its own terms.

**Terminal target: ratatui 0.30.x.** Largest ecosystem, immediate-mode rendering fits a pure `view` function, and an official snapshot-testing recipe exists.

**The `Action` enum is the feature map.** Grok's team built a feature map so agents share names for what the app can do. Ansuz's `Action` enum is that map, enforced: `#![deny(clippy::wildcard_enum_match_arm)]` turns an unhandled action into a compile error in any target that forgot to wire it, not a runtime gap discovered later. A parity test then walks every action and asserts each target declares a binding for it.

**Desktop and web shell: Tauri 2.x, with Dioxus as the UI layer inside it.** Tauri is the only shell studied with a working, compile-time-resolved, deny-by-default permission system covering every call from the UI into Rust; rebuilding that from the raw webview libraries underneath it would mean redoing already-verified work. Dioxus is the only UI framework here with a shipped fix for the talk's headline example — `use_effect` has no dependency array to forget, closing that whole class of bug by construction. Leptos and Yew weren't in scope for this research and aren't claimed to be worse; that's a gap, not a verdict, if either matters later.

**Crate layout**, modeled on how Dioxus itself isolates its renderer crates (its `hooks` crate keeps web-only dependencies in `[dev-dependencies]`, never in normal dependencies, so a hooks consumer can't accidentally pull in a renderer):

- `ansuz-core` — the headless core: `Action`, `Model`, `update`, `ViewModel`. No UI code, no renderer dependency.
- `ansuz-ui` — Dioxus components for desktop and web, depending on `ansuz-core` only.
- `ansuz-tui` — the ratatui terminal view, depending on `ansuz-core` only.
- `ansuz-backend` — only created if a standalone headless service is needed (see Approaches). Depends on no other Ansuz crate yet; nothing else depends on it.
- `ansuz-sync` — optional, opt-in: offline queueing and conflict resolution, plugged into `ansuz-core` as one more handled `Effect`, not baked into the core itself. An app that never needs sync never depends on this crate.
- `ansuz-config` — typed, layered configuration (`Ansuz.toml`, then `ANSUZ_*` environment variables, then flags) behind `ansuz_config::load`. The only crate allowed to depend on `figment`; `ansuz-core` stays free of I/O.
- `ansuz-data` — optional data layer: `SeaORM` over SQLite (offline desktop) and Postgres (server), reachable only through `connect_and_migrate`. The only crate allowed to depend on `sea-orm` unless an app names its own data crate in `deny.toml`.

**Enforced, not just conventional:** a `cargo-deny` ban lists `ansuz-backend` as forbidden in `ansuz-ui`'s and `ansuz-tui`'s dependency tree, and a CI step (`cargo tree -i ansuz-backend -p ansuz-ui` must print nothing) backs it up — Ansuz's version of Dune's banned `electron/main` → `electron/renderer` import.

**Front end: SPA first.** The web target is a single-page app: Dioxus compiled to WASM with its client-side router, running the same `ansuz-ui` components as the Tauri desktop webview. Server-side rendering and hydration are opt-in per app, not the default; internal FNF tools don't need SEO. React, Vue and other JavaScript front ends are a non-goal: the lints, banned APIs and exhaustive-`Action` check only work on Rust, so a JS front end would sit outside every guardrail. Tauri can still host one as a deliberately unguarded escape hatch, marked with a named-ceiling comment like any other override.

**Data layer: `ansuz-data`, optional, no custom ORM.** Building an ORM is a large scope with no upside, so Ansuz wraps an existing one behind one optional crate that depends on no other Ansuz crate. Recommended default: SeaORM (built on sqlx), because an offline desktop app needs SQLite while a server needs Postgres, and one entity model across both beats two hand-written query sets. sqlx's compile-time `query!` macros are tied to one database at a time (from memory, not re-verified). Migrations are mandatory. The raw connection pool is banned outside `ansuz-data` by `cargo-deny` and Clippy `disallowed-types`, the same mechanism as the crate-boundary ban above. Raw sqlx stays available for hot queries as a labeled escape hatch with a named-ceiling comment. If an app only ever targets one database, sqlx alone is the better default.

**Built (2026-12-11):** `ansuz-data` exposes `connect_and_migrate::<Migrator>(url)`, the only way to obtain a `Db`, so a connection whose migrations have not run does not exist. Features `sqlite` (default) and `postgres` pick the compiled drivers; the URL scheme picks the backend at runtime. `deny.toml` bans `sea-orm` and `sea-orm-migration` outside `ansuz-data` and bans `sqlx` outside SeaORM's own crates; an app adds its own data crate to those wrapper lists, with a comment saying why. A Clippy `disallowed-types` ban on `sea_orm::DatabaseConnection` backs it up, lifted only inside `ansuz-data`; it was tested against crates that do not depend on SeaORM and does not warn there.

**Config.** One typed `Config` struct built with `figment` (0.10.19): `Ansuz.toml`, then `ANSUZ_*` environment variables, then CLI flags, each layer overriding the one before. A missing or mistyped value fails at startup with a message naming the key. This is the Spring Boot `@ConfigurationProperties` equivalent. Built as `ansuz-config`: `load::<T>(file, overrides)` layers the three sources, and a missing or mistyped value fails with a message naming the key. figment spells an env-sourced key the way the variable does (`PORT`, not `port`). `std::env::set_var` is banned in `clippy.toml` with a message pointing here.

**Most terminal screens need zero hand-written terminal code.** `ansuz-core` defines a small, fixed vocabulary of screen shapes — form, list, table, confirm, log — as one `Screen` enum. `ansuz-tui` ships a single generic renderer, `render(&Screen, frame)`, written once by Ansuz itself. An app screen that fits the vocabulary is just a `Screen` value built from the same data the Dioxus view already uses; no per-screen ratatui code at all. This is different from the one-tree-everywhere approach Dioxus tried and dropped: the vocabulary here is small and fixed, so one generic interpreter can stay correct, instead of trying to map arbitrary HTML and CSS onto terminal cells.

A screen with a layout outside that vocabulary can override with a hand-written ratatui view for that one screen — the vocabulary is a default path, not a hard wall. This stays the exception: every override must carry a named-ceiling comment (same spirit as a `ponytail:` marker elsewhere in this proposal), so an agent reaching for a custom screen out of habit, instead of real need, shows up in review instead of quietly becoming the norm. A deliberate, named ceiling (`ansuz: generic Screen vocabulary covers forms/lists/tables; custom layouts need a manual ansuz-tui view`), not a silent gap.

## Guardrails

Researched against the Rust API Guidelines, the Clippy Book, Microsoft's Pragmatic Rust Guidelines (which names AI-agent failure modes directly, e.g. tautological tests, single-item-path violations), Effective Rust, and the cargo-deny and cargo-vet books. Current stable Rust is 1.100.0 (2026-11-12), edition 2024.

**The enforcement ladder, strongest rung first:**

1. **API and type design.** Sealed traits, newtypes, capability tokens instead of raw `unsafe fn`, a typestate split between render and event contexts so a signal can't be written mid-render.
2. **Compiler lints** (`[workspace.lints.rust]`): `unsafe_code = "forbid"` (a `forbid` can't be undone by a later `#[allow]`), `missing_docs`, `unreachable_pub`, and the rest, deny-level.
3. **Clippy groups** (`[workspace.lints.clippy]`, each group at `priority = -1`): correctness deny, the rest warn or deny per rule. Never turn on the whole `restriction` or `nursery` group; cherry-pick.
4. **`clippy.toml` bans with a reason.** The exact mechanism Dune uses: `disallowed-methods`, `-types` and `-macros`, each carrying why it's banned and what replaces it. For example, `std::time::Instant::now` is banned because it panics on the web build target; `ansuz::time::Instant::now` replaces it.
5. **`cargo-deny` crate-boundary rules.** A workspace-level ban stops the UI crate from pulling in the database driver directly, or the desktop crate from depending on it outside its own wrapper — Ansuz's version of Dune's banned cross-folder imports.
6. **Compile-fail tests** (`trybuild`) pin that a sealed trait or a custom error message actually fails to compile, with the error text committed.
7. **Verification tools:** Miri for the one crate allowed `unsafe`, `cargo-mutants` to catch tests that pass even when the logic is wrong, `cargo-semver-checks` to catch a breaking public-API change before it ships.
8. **AGENTS.md**, last and thinnest: only the handful of naming and design judgment calls no lint can express.

**Gaps no existing tool catches — Ansuz has to build these itself**, the same way Dune banned `useEffect`:

- Rules of hooks (no conditional or looped hook calls) — needs a proc-macro visitor, as Dioxus already builds.
- A signal written during render, or read and written by the same effect — needs the render/event typestate split above.
- A blocking call made from inside async code — Clippy's bans are crate-wide, not context-aware; needs a custom lint.
- Generic naming smells (`*Manager`, `*Service`, `*Factory`) — needs a custom lint or a CI script.

**Coverage gate (decided 2026-12-11).** Unit tests must cover at least 90% of lines, in the framework and in every app built on it. The mechanism is `cargo llvm-cov --workspace --fail-under-lines 90` (alias `cargo cov`), run by a shared CI workflow that apps call with three lines of YAML; the threshold is fixed inside the workflow, so an app cannot lower it. A library cannot force an app to run a check, so an app is bound once it calls the workflow and marks it required in branch protection. Known limits: the gate measures the workspace total rather than each file, and the lines of the tests themselves count toward it.

**Starter files** (`Cargo.toml` workspace lints, `clippy.toml`, `rustfmt.toml`, `deny.toml`) are drafted and ready to paste once the repo is created — ask and I'll add them as an appendix or a separate file.

**Authorization, out of the box.** This is inherited automatically from choosing Tauri as the shell, not built separately: every command has zero access by default, and only runs if a capability file explicitly grants it. An unknown or ungranted permission fails the build, not a runtime check — the same "error names the fix" principle as the lint baseline above. The app author still declares which commands get which permissions on purpose; that's the one piece of friction this is supposed to keep.

**Backend authorization and API annotations.** The Tauri capability system above covers calls from the UI into Rust; it does not cover HTTP routes on a standalone `ansuz-backend`. For those, every endpoint must declare either `requires = "orders:write"` or an explicit `public` in its `#[endpoint(..)]` attribute. An endpoint with neither fails the build, or the boot-time check, with an error naming the fix: Rocket's Sentinel idea applied to routes. That one attribute is the only custom annotation. The rest of the Spring Boot set already exists and is reused, not wrapped: Salvo `#[endpoint]` for routes and OpenAPI, Dioxus `#[server]` for in-app calls, `#[derive(Validate)]` from the `validator` crate for request validation (not verified this session), and one `Error` type implementing the response trait in place of `@ExceptionHandler`. Two Spring features are skipped on purpose: dependency injection (state is passed explicitly, through Salvo's `Depot`) and `@Transactional` (an explicit `Tx` argument). Rust has no runtime proxies, and a macro faking them would hide control flow from the agent reading the code.

**Built (2026-12-11):** the rule is enforced twice, by the type system and by the macro. `EndpointDescriptor` in `ansuz-backend` has a required `access: Access` field (`Access::Public` or `Access::Requires("orders:write")`) with no default, so an endpoint that declares neither does not compile. `VerifiedService::authorize(method, path, granted)` denies unknown routes by default and names the missing permission. The macro that generates descriptors landed as one attribute, `#[endpoint(method, path, public | requires = "resource:action", capabilities(..))]`, instead of separate `#[requires]` and `#[public]`: a standalone attribute cannot detect an endpoint that has none, while the combined one refuses to compile without an access. Salvo is wired in through two hoops that return 403: `AccessGuard` (deny by default, applied to the whole router) and `RouteGuard` (the endpoint's own access, attached to the route Salvo matched). A security review of this code found that re-reading the URL can disagree with the router, so the matcher now refuses non-canonical paths and picks the most specific route regardless of registration order, and `RouteGuard` removes the disagreement for routes that matter.

**JSON and panics in the backend, verified against current docs.** JSON needs zero setup: it's a default-enabled feature in axum (and built in to Salvo's extractors). The ordinary error path is also near-free — a handler returns `Result<T, E>`, and anything implementing `IntoResponse` converts automatically; write one `IntoResponse` impl per error type, once. The one thing that does need an explicit decision is an actual panic (not an app error): `tower_http::catch_panic::CatchPanicLayer` converts a panic into a 500 instead of killing the connection, but it sits behind its own feature flag and a specific tower-http version axum expects — pin it deliberately. Since app-level `panic!` is already denied by the lint baseline, this layer is a backstop against a *dependency's* panic, cheap to add when the workspace builds with `panic = "unwind"`, and physically impossible to use if a crate instead builds with `panic = "abort"` for a smaller binary — whichever is chosen, name it as a deliberate ceiling, not an oversight.

## Verification story

**Runtime.** In-process test clients are the default agent-facing harness everywhere — Tauri's mock runtime, a generic test client for any standalone backend, mirroring each framework's own best pattern rather than inventing a new one. For end-to-end checks: Tauri's WebDriver bridge (its own README calls it pre-alpha — budget for that), Dioxus's devtools protocol for live inspection, and the terminal-testing stack from the architecture section (ratatui snapshots, a PTY-driven harness, recorded sessions) for `ansuz-tui`.

**Property and fuzz testing.** None of the three backend frameworks studied actually run their fuzz targets continuously — Rocket and Dioxus only compile theirs in CI, never execute them; warp has none at all. Salvo is the exception: nine fuzz targets on a real schedule. Ansuz copies Salvo's cadence (briefly on every PR, longer on a schedule) and Rocket's specific technique — a differential check that a boot-time validator agrees with the runtime matcher — applied to Ansuz's own router and permission resolver.

**Formal verification.** None of the five repos use TLA+ or Lean; that's a real gap in the ecosystem, not a pattern to copy wholesale. In the talk's own words, this layer is "not a silver bullet." Reserve it for one high-value invariant if any — the permission-resolution logic is the strongest candidate, since a bug there is a security bug, not a convenience bug.

**Review as evidence, not diff.** Following the talk directly: a PR's checks produce a screenshot or short recording of the screen it touched, plus the exhaustive-match compile pass from the architecture section proving every target still handles every action. A human reviews those artifacts, not the raw diff, for most PRs.

## Roadmap

A real app comes before general-purpose polish, per the talk's own closing point: automating a sloppy inner loop just produces more slop, faster.

1. **Decide the open questions below** — audience, first app, and backend shape gate everything after this point.
2. **Workspace skeleton.** Create `ansuz-core`, `ansuz-ui`, `ansuz-tui`, and the lint baseline from the Guardrails section (`Cargo.toml` workspace lints, `clippy.toml`, `rustfmt.toml`, `deny.toml`), with the crate-boundary ban wired into CI from day one — not advisory, unlike three of the five repos studied.
3. **Wire Tauri + Dioxus to one real small screen or two**, enough to prove the IPC and permission system end to end.
4. **Add the terminal view** (`ansuz-tui`) against the same core, plus the parity test that fails the build if any target doesn't handle an action.
5. **Turn on continuous fuzzing** of the router/permission resolver on Salvo's cadence, and the in-process test clients as the default way agents verify their own work.
6. **Build the first real app against Ansuz**, not a toy. This is also when AGENTS.md gets written short, pointing at the checks rather than repeating them. If this app needs a standalone backend, re-run axum through the same lint/CI/fuzzing comparison Rocket, warp and Salvo already got (see Approaches) before committing — it was never in the original scope, despite being the most-downloaded option by a wide margin.
7. **Later, as the codebase proves out:** the framework-specific custom lints from the Guardrails gaps list (hook-order, blocking-in-async, naming), and the one formal-verification candidate from Verification, if it still looks worth it once there's a real permission-resolution implementation to check.

## Implementation status

As of 2026-12-11 the workspace builds and passes `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and `cargo deny check bans licenses sources`. The core, sync and config logic is std-only; the targets use Dioxus and ratatui, the backend uses Salvo, the data layer uses SeaORM. Line coverage is 99.0% against the mandatory 90% gate, with every file at 89% or above. Everything was built and verified on the remote VM (Rust 1.100).

| Crate | State | What exists | Not built yet |
| --- | --- | --- | --- |
| `ansuz-core` | built | `App` trait, `Effect`, `ActionCatalog` and parity check, `Signal` with render/event typestate, `Screen` vocabulary, `InstantMillis` | |
| `ansuz-ui` | built, partial | `CapabilityManifest` (deny by default), `UiHarness`, Dioxus `ScreenView` for every `Screen` shape | Tauri shell (documented pattern only; needs WebView libraries), click and browser tests |
| `ansuz-tui` | built | `render_screen` with wrapping, ratatui `draw` and `draw_screen`, `action_for_key`, `CustomTuiOverride` with the named-ceiling check | Display-cell width for wide glyphs |
| `ansuz-backend` | built | Sentinel boot check, required `access`, `authorize` and `authorize_request` (canonical paths only, most specific match, ties fail closed), Salvo `AccessGuard` and per-route `RouteGuard`, `#[endpoint]` | OpenAPI stacking test |
| `ansuz-macros` | built | `#[endpoint]` with compile-time access, method and path checks | |
| `ansuz-sync` | built, partial | `HlcClock` with a drift limit, `HlcTimestamp`, `LwwRegister`, `OfflineQueue` with `Transport`, `SyncEffect`, snapshot and restore | A network transport and storage backend (the app supplies both) |
| `ansuz-config` | built | `load::<T>(file, overrides)` over `Ansuz.toml`, `ANSUZ_*`, flags | CLI parsing (the app brings its own) |
| `ansuz-data` | built | `connect_and_migrate`, `sqlite` and `postgres` features, `cargo-deny` and Clippy one-door rules, Postgres test | |

Known gaps between prose and enforcement: `AGENTS.md` does not claim a slice-indexing ban, because `clippy::indexing_slicing` is not enabled; the render/event contexts are protected by a Clippy ban rather than the type system; and Miri, `cargo-mutants` and `cargo-semver-checks` are not run. The full list is in the specification.

Detail lives in [`specification.md`](specification.md) (what each crate promises) and [`architecture.md`](architecture.md) (schematics).

## Open questions

The first question decides how much of Ansuz is enforced rules versus a general-purpose public API.

**My recommendations, if you'd rather take defaults than decide each one:**

- **Audience:** decided — the ForknFind team first. The repository is public (MIT) from 2026-12-11, but no spend on public-API polish until a real app proves it out.
- **Terminal views:** decided — separate view per screen, sharing one core (`ansuz-tui` + the `Screen` vocabulary). One UI definition everywhere was tried by Dioxus and dropped.
- **First app:** can't pick this one for you — it has to be a real app you actually need. Best candidate is something small that touches all three targets early (desktop, web, and terminal), not a toy. Which project did you have in mind?
- **Backend shape:** decided — Dioxus `#[server]` functions inside the app crate by default; stand up `ansuz-backend` only when something must run headless with no Dioxus client attached.
- **Mobile:** decided — not part of phase 1, may come in a future phase. Tauri already supports iOS/Android, so revisiting later is cheap; no mobile-specific UI work now.
- **Offline and sync:** decided — offline support is required from the start; sync ships as the separate, optional `ansuz-sync` module apps opt into, not hardwired into `ansuz-core`.
- **SPA front end and API annotations:** decided — the web target is an SPA (Dioxus WASM), SSR is opt-in, no JS-framework front ends, and one custom annotation (`#[endpoint(.., public | requires = "resource:action")]`); everything else reuses Salvo, Dioxus and `validator` attributes.
- **Data layer:** decided — `ansuz-data` with SeaORM as the default across SQLite (offline desktop) and Postgres (server), raw sqlx as a labeled escape hatch. Built 2026-12-11. sqlx alone only if an app targets a single database and wants compile-time-checked SQL.
- **Test coverage:** decided — at least 90% line coverage is mandatory for the framework and for every app, enforced by `cargo cov` and the shared CI workflow.
- **License and naming:** decided and applied. The framework is renamed **Ansuz** throughout this proposal — `rune` was already taken on crates.io by an unrelated, actively maintained embeddable scripting language for Rust (rune-rs/rune, companion crates rune-cli, rune-wasm, rune-languageserver).

* [x] **Audience:** decided — the ForknFind team first. The repository is public from 2026-12-11 under the MIT licence, but no effort goes into public-API polish until a real app proves it out.
* [x] **Terminal views:** decided — separate view per screen, sharing one core.
* [ ] **First app:** which real app will Ansuz be built against first? Frameworks built without a real app tend to guess wrong.
* [x] **Backend shape:** decided — Dioxus server functions inside the app crate by default.
* [x] **Mobile:** decided — not part of phase 1, may come in a future phase.
* [x] **Offline and sync:** decided — offline required, sync is a separate opt-in module (`ansuz-sync`). TLA+ targets that module specifically, since conflict resolution is where state bugs live.
* [x] **SPA front end and API annotations:** decided — SPA first, SSR opt-in, one custom authorization annotation.
* [x] **Data layer:** decided — SeaORM default across SQLite (offline desktop) and Postgres (server), built as `ansuz-data`.
* [x] License and naming: decided — public crate name is **Ansuz**, licensed **MIT**.
* [x] **Test coverage:** decided — at least 90% of lines, mandatory for the framework and every app.
