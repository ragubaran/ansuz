# Ansuz architecture schematics

Diagrams for the framework described in [`specification.md`](specification.md). They render on
GitHub. Solid boxes exist in the code today; dashed boxes are planned and not built.

1. [Crate map](#1-crate-map)
2. [One core, three targets](#2-one-core-three-targets)
3. [The update loop](#3-the-update-loop)
4. [Screen vocabulary and the override](#4-screen-vocabulary-and-the-override)
5. [Backend boot and request authorization](#5-backend-boot-and-request-authorization)
6. [Data layer](#6-data-layer)
7. [Configuration layers](#7-configuration-layers)
8. [Offline queue and sync](#8-offline-queue-and-sync)
9. [The enforcement ladder](#9-the-enforcement-ladder)
10. [Verification pipeline](#10-verification-pipeline)

## 1. Crate map

Arrows point from a crate to what it depends on. The dotted arrow is a dependency that
`cargo deny` and the verification command reject.

```mermaid
flowchart LR
  subgraph shared["Shared, no I/O"]
    core["ansuz-core<br/>App, Effect, Screen, typestate"]
  end
  subgraph targets["Targets"]
    ui["ansuz-ui<br/>capability guard, harness, ScreenView"]
    tui["ansuz-tui<br/>Screen renderer, ratatui, keys"]
  end
  subgraph optional["Optional"]
    sync["ansuz-sync<br/>offline queue, HLC, LWW"]
    backend["ansuz-backend<br/>Sentinel, access, Salvo guard"]
    macros["ansuz-macros<br/>endpoint attribute"]
    data["ansuz-data<br/>SeaORM, migrations"]
  end
  config["ansuz-config<br/>layered config"]
  figment{{"figment"}}
  seaorm{{"sea-orm"}}
  dioxus{{"dioxus"}}
  ratatui{{"ratatui"}}
  salvo{{"salvo"}}

  ui --> core
  tui --> core
  sync --> core
  ui --> dioxus
  tui --> ratatui
  backend --> macros
  backend --> salvo
  config --> figment
  data --> seaorm
  ui -. "banned" .-> backend
  tui -. "banned" .-> backend
```

## 2. One core, three targets

All state and logic live in the core. Each target renders the same `ViewModel` and sends `Action`s
back.

```mermaid
flowchart TB
  core["ansuz-core<br/>Model + update + view"]
  vm(["ViewModel"])
  screen(["Screen"])
  core --> vm
  vm --> screen

  subgraph desktop["Desktop"]
    tauri["Tauri 2 shell<br/>deny-by-default capabilities"]:::planned
    dioxus_d["Dioxus ScreenView"]
  end
  subgraph web["Web SPA"]
    dioxus_w["Dioxus ScreenView on WASM"]
  end
  subgraph terminal["Terminal"]
    tui["ansuz-tui render_screen"]
    ratatui["ratatui draw_screen<br/>action_for_key"]
  end

  vm --> dioxus_d
  vm --> dioxus_w
  screen --> tui
  tui --> ratatui
  tauri --> dioxus_d
  dioxus_d -->|"Action"| core
  dioxus_w -->|"Action"| core
  ratatui -->|"Action"| core

  harness["UiHarness<br/>in-process tests"]
  harness -->|"dispatch"| core

  classDef planned stroke-dasharray: 5 5;
```

## 3. The update loop

`update` is pure. It returns effects as data; the shell performs them.

```mermaid
sequenceDiagram
  participant Shell as Target shell
  participant Update as App::update
  participant View as App::view
  participant Screen as App::screen
  participant Host as Host runtime

  Shell->>Update: Action
  Update-->>Shell: Vec of Effect
  loop each Effect
    alt Dispatch
      Shell->>Update: follow-up Action
    else ScheduleAfter
      Shell->>Host: timer then Action
    else PersistLocal
      Shell->>Host: store key and payload
    else Custom
      Shell->>Host: extension handles it
    end
  end
  Shell->>View: view(Model, RenderContext)
  View-->>Shell: ViewModel
  Shell->>Screen: screen(ViewModel)
  Screen-->>Shell: Screen value
```

Action parity: every target must bind every action.

```mermaid
flowchart LR
  action["new Action variant"] --> compile{"every match<br/>handles it?"}
  compile -->|"no"| fail1["compile error<br/>wildcard_enum_match_arm"]
  compile -->|"yes"| bind{"every target binds it<br/>non-empty?"}
  bind -->|"no"| fail2["ParityError<br/>verify_action_parity"]
  bind -->|"yes"| ok["builds and passes"]
```

## 4. Screen vocabulary and the override

```mermaid
flowchart TB
  need["a screen is needed"] --> fits{"fits Form, List,<br/>Table, Confirm or Log?"}
  fits -->|"yes"| value["build a Screen value<br/>in App::screen"]
  value --> render["render_screen<br/>one generic renderer, no per-screen code"]
  render --> frame["TerminalFrame<br/>snapshot testable"]
  fits -->|"no"| custom["implement CustomTuiOverride"]
  custom --> reason{"ceiling_reason starts with<br/>NAMED_CEILING_PREFIX?"}
  reason -->|"no"| err["MissingCeilingReasonError"]
  reason -->|"yes"| okc["render_custom_override<br/>draws the custom view"]
  okc --> review["override stays visible in review"]
```

## 5. Backend boot and request authorization

```mermaid
flowchart TB
  subgraph boot["Boot"]
    b1["ServiceBuilder::new"] --> b2["provide capabilities"]
    b2 --> b3["register_endpoint<br/>method, path, access, required capabilities"]
    b3 --> b4{"build:<br/>every required capability provided?"}
    b4 -->|"no"| b5["SentinelBootError<br/>names route and missing type"]
    b4 -->|"yes"| b6["VerifiedService"]
  end

  subgraph request["Request"]
    r1["authorize(method, path, granted)"] --> r2{"endpoint registered?"}
    r2 -->|"no"| r3["UnknownEndpoint<br/>deny by default"]
    r2 -->|"yes"| r4{"access"}
    r4 -->|"Public"| r5["Ok"]
    r4 -->|"Requires p"| r6{"p in granted?"}
    r6 -->|"yes"| r5
    r6 -->|"no"| r7["MissingPermission p"]
  end

  b6 --> r1
  attrs["endpoint attribute<br/>generates the descriptor"] -.-> b3
  b6 -.-> guard["AccessGuard Salvo hoop<br/>403 on deny, canonical paths only"]
  b3 -.-> route["RouteGuard per route<br/>no URL parsing, cannot disagree with the router"]

  classDef planned stroke-dasharray: 5 5;
```

An endpoint without `access` does not compile, so the "forgot to protect it" case never reaches boot.

## 6. Data layer

```mermaid
sequenceDiagram
  participant App as App data crate
  participant Data as ansuz-data
  participant ORM as SeaORM
  participant DB as SQLite or Postgres

  App->>Data: connect_and_migrate(Migrator, url)
  Data->>ORM: Database::connect(url)
  ORM->>DB: open connection
  DB-->>ORM: connection
  Data->>ORM: Migrator::up(connection)
  ORM->>DB: apply pending migrations
  alt a migration fails
    DB-->>Data: error
    Data-->>App: Err(DbErr), no Db exists
  else all applied
    Data-->>App: Db
    App->>DB: Entity queries through db.conn()
  end
```

Where each database runs:

```mermaid
flowchart LR
  desktop["Desktop app<br/>offline"] -->|"sqlite url, feature sqlite"| sqlite[("SQLite file")]
  server["Server or backend"] -->|"postgres url, feature postgres"| pg[("Postgres")]
  entities["one set of SeaORM entities"] --- desktop
  entities --- server
```

Who may touch the driver, enforced by `deny.toml`:

```mermaid
flowchart LR
  ui["ansuz-ui, ansuz-tui"] -. "banned" .-> orm["sea-orm"]
  data["ansuz-data"] --> orm
  appdata["app data crate<br/>added to wrapper list"] --> orm
  orm --> sqlx["sqlx<br/>only via SeaORM crates"]
```

## 7. Configuration layers

Later layers win. A bad value fails at startup and names the key.

```mermaid
flowchart LR
  file["Ansuz.toml<br/>skipped if missing"] --> merge
  env["ANSUZ_ environment variables<br/>double underscore nests"] --> merge
  flags["overrides<br/>CLI flags"] --> merge
  merge["merge, later wins"] --> extract{"extract into<br/>typed struct"}
  extract -->|"ok"| cfg["typed Config"]
  extract -->|"missing or wrong type"| err["ConfigError<br/>names the key"]
```

## 8. Offline queue and sync

```mermaid
flowchart TB
  clock["HlcClock tick"] --> enq
  edit["local mutation"] --> enq["OfflineQueue::enqueue<br/>sequence id, HlcTimestamp"]
  enq --> pending["pending in FIFO order"]
  pending --> send["flush through Transport<br/>app supplies the network"]
  send --> ack["server acknowledges up to N"]
  ack --> prune["acknowledge_through N<br/>drops entries up to N"]

  remote["remote value + HlcTimestamp"] --> admit{"HlcClock admit:<br/>within max drift of now?"}
  admit -->|"no"| drift["ClockDrift, clock unchanged"]
  admit -->|"yes"| merge["LwwRegister::merge"]
  merge --> cmp{"remote timestamp higher?<br/>wall, then counter, then node id"}
  cmp -->|"yes"| take["take remote value, return true"]
  cmp -->|"no"| keep["keep local value, return false"]

  classDef planned stroke-dasharray: 5 5;
```

Merge is order-independent and idempotent, so devices converge regardless of arrival order.

## 9. The enforcement ladder

Strongest rung first. A rule goes on the highest rung that can carry it; prose is the last resort.

```mermaid
flowchart TB
  r1["1. API and type design<br/>required fields, typestate, one constructor"]
  r2["2. Compiler lints<br/>unsafe_code forbid, missing_docs"]
  r3["3. Clippy groups and lints<br/>unwrap_used, wildcard_enum_match_arm"]
  r4["4. clippy.toml bans<br/>each message names the replacement"]
  r5["5. cargo-deny rules<br/>crate boundaries, wrapper lists, licences"]
  r6["6. Tests<br/>parity, snapshots, harness, 90% line coverage gate"]
  r7["7. Verification tools<br/>Miri, mutants, semver-checks (not run yet)"]:::planned
  r8["8. AGENTS.md<br/>only what no tool can express"]
  r1 --> r2 --> r3 --> r4 --> r5 --> r6 --> r7 --> r8

  classDef planned stroke-dasharray: 5 5;
```

## 10. Verification pipeline

```mermaid
flowchart LR
  fmt["cargo fmt --check"] --> clippy["cargo clippy<br/>workspace, all targets, -D warnings"]
  clippy --> test["cargo test --workspace"]
  test --> cov["cargo llvm-cov<br/>fail under 90% of lines"]
  cov --> deny["cargo deny<br/>bans, licences, sources"]
  deny --> tree["cargo tree -i ansuz-backend<br/>for ui and tui must be empty"]
  tree --> done["ready to commit"]
```
