# Plan: ROS2-style Extension API for Steel ("Steel Graph")

> Status: **concept v2**. v1 was checked against the eight extensions that must be ported and could not carry them. This version adds in-tick rules, startup content requests, Actions, and orders the phases by extension stack. Tasks are tracked in [`todo.md`](todo.md).

## Context
Steel has no plugin or event system yet (`steel-core/src/server/resources/mod.rs:6`; README: "Plugins are not available yet"). Eight extensions written for the old native API (`steel-extension-api`, stabby dylibs) will be ported:

| Extension | Kind | Doc |
|---|---|---|
| world-cloner | RAM world templates and clones | [world-cloner.md](world-cloner.md) |
| arena-manager | PvP matches in cloned arenas | [arena-manager.md](arena-manager.md) |
| game-orchestrator | Queues, kits, tournament control | [game-orchestrator.md](game-orchestrator.md) |
| stats-visualizer | Leaderboard holograms | [stats-visualizer.md](stats-visualizer.md) |
| minigame | Rooms with temporary domains | [minigame.md](minigame.md) |
| spleef | Complete minigame with bots | [spleef.md](spleef.md) |
| magic | Wand, spells, mana | [magic.md](magic.md) |
| food-rules | Food exhaustion game rule | [food-rules.md](food-rules.md) |

v1 only offered "observe after, request next tick". With that, magic, spleef and food-rules could never be ported, the other five were blocked on missing server features, and phases 1–4 unblocked none of them.

## Decisions
| Topic | Decision |
|---|---|
| Model | Out-of-process **nodes** on Zenoh, plus **declarative rules** that Steel evaluates inside the tick. There is no native dylib track |
| Middleware | ROS2-*style* on **Zenoh**, embedded in Steel, with no ROS2 install. Multi-language nodes are deferred; the wire format keeps them possible |
| Message format | **Protobuf**. Steel's own messages live in `steel-msgs` (protox, no `protoc` needed) |
| Extension contracts | Each extension owns a `<ext>-msgs` crate with proto package `<ext>.v1`. The version is part of the key path (`<ns>/srv/arena_manager/v1/match/start`). Every node answers a `describe` service with its `FileDescriptorSet` |
| Events | Facts, published *after* they happen. Every event carries an envelope `{tick, seq}` (`seq` is global across topics). The in-process queue is bounded; on overflow Steel publishes a **gap marker** instead of silently dropping. Nodes resync through **snapshot services**. The tick never blocks |
| Requests | Services become `ServerJob`s, applied in the next job phase. The reply is sent after the job has been applied |
| Long operations | **Minimal ROS2 Actions**: goal service (accepted + goal id), status/result topic, cancel service. Backed by multi-tick `ServerJob`s (`JobPoll::Pending`) |
| Rules | Fixed **typed vocabulary** (protobuf): event kind + filters → actions. Evaluated synchronously in the tick. Details in [Rules](#rules) |
| Rule lifetime | Per rule `on_owner_lost = remove \| keep` (default `remove`). Rules are never persisted across server restarts; nodes push them again on start. Steel tracks them by owner node + rule id |
| Content | **Live content requests at startup**, before the registries freeze. Details in [Content](#content). This deliberately overrides the AGENTS.md rule against runtime data for extension content (approved) |
| Terrain generators | Not supported. Fixed maps (e.g. spleef's lobby and arena) are saved worlds used as **world-cloner templates** |
| Commands | A node sends a typed command tree. Steel parses arguments, checks permissions and resends the tree. Execution reaches the node through `executes_suspended` with the full sender context. Name collisions fall back to the namespaced form (`/magic:kit`) |
| Suggestions | Arguments reference named **suggestion sets** (e.g. `orchestrator:game_types`) that the owning node updates through a service. Steel answers completions synchronously from the cached set |
| Items | `ItemStack { item, count, components }` with components as SNBT text. An inventory snapshot is a list of slots plus the game mode. Steel validates on receipt and returns an error reply for bad input |
| Text | Vanilla JSON text components everywhere. `steel-node` has a plain-text helper |
| minigame | Stays a node: room id + services (`create`, `join`, `leave`, `start_arena`, `enter_arena`, `close`) + a phase/arrivals topic. Player transfers and domain retirement become Steel Actions, so arena-manager no longer depends on minigame |
| Bots | A host feature with spawn/despawn Actions. A node publishes `BotInput` on a per-bot topic; Steel applies the latest input each tick and holds it if none arrives. State comes from a bot state topic and a block-region snapshot service |
| Tick | `server/tick` topic (tick number, frozen flag, tick rate), published only while it has subscribers |
| Transport/trust | Unix socket on localhost with file mode 0600. On Windows, TCP 127.0.0.1 plus a random per-start token passed to nodes by env and checked by Zenoh auth. Local nodes are fully trusted in v1. Remote access is opt-in via Zenoh TLS + auth + ACL |
| Permissions | Command nodes declare permission keys, and Steel checks them. A `permission/check` service lets nodes check a player's permission |
| Launch | **Steel supervises** from `config/extensions.toml`: `depends`, `required`, restart policy (`never \| on-failure \| always`). Details in [Startup](#startup) and [Supervisor](#supervisor) |
| Config and data | The supervisor passes `STEEL_NODE_DATA_DIR` (`extensions/<name>/`). The node owns its `config.toml` and data files there. Parameters are only for runtime-tunable scalars, with initial values from `extensions.toml` |
| Core boundary | **steel-core stays transport-free**: it emits a native event enum into a non-blocking sink, evaluates rules natively, and receives requests as `ServerJob`s |
| Client libs | Rust `steel-node` only. No Python client for now |
| Cargo feature | `graph` on the `steel` binary, **on by default** |

## Concept: ROS2 → Steel mapping
| ROS2 | Steel Graph |
|---|---|
| Node | A process with a name and a Zenoh liveliness token `<ns>/@node/<name>`. The server itself is the node `steel` |
| Topic | Zenoh pub/sub on `<ns>/topic/<path>`. Payload is protobuf; the type name goes in the Zenoh encoding |
| Service | Zenoh queryable on `<ns>/srv/<path>`. The query payload is the request; the reply is protobuf |
| Action | Goal service + status/result topic + cancel service on `<ns>/action/<path>/...` |
| Parameters | Per-node services `<ns>/node/<name>/param/{get,set,list}` + a `param_events` topic |
| Launch | `config/extensions.toml`, executed by the Steel supervisor |
| `ros2` CLI | `steel-ctl`: node/topic/service/action/param introspection, decoding through each node's `describe` descriptors |
| (no equivalent) | **Rules**: data pushed by nodes, evaluated by Steel in the tick |
| (no equivalent) | **Content requests**: typed registrations sent once at startup |

`<ns>` defaults to `steel` and is configurable. It plays the role of a ROS domain/namespace.

## Semantics

### Events
- Published after the fact, read-only, never changing control flow.
- Envelope `{tick, seq}`: consumers can group by tick (arena-manager's "all deaths of one tick" draw rule) and order across topics (a quit after a death).
- On queue overflow Steel publishes a gap marker carrying the first lost `seq`. A node that sees a gap, or that has just restarted, rebuilds its state through snapshot services (`players/list`, `worlds/list`, later more).
- Events carry the context consumers need (names, world, game type) so they need no extra round-trips.

### Requests and Actions
- A service call becomes a `ServerJob` and is applied in the next job phase (`steel-core/src/server/run_loop.rs:275`).
- Work that spans ticks (world clone/create/remove, domain transfer, domain retirement, bot spawn) is an Action. The job stays `Pending` across ticks; status changes are published; cancel maps to `ServerJob::cancel`.
- Jobs cancelled during shutdown (`jobs.cancel_all()`, `run_loop.rs:325`) still send an error reply or a failed status.

### Rules
- Shape: **event kind + filters → actions**.
- Filters (initial set, grown per phase): item, block, world, region, sign-text pattern, player-data comparison, permission.
- Actions: cancel, set or multiply an amount, rewrite text, emit to a topic.
- The node gets the emitted event afterwards and does the follow-up work through services (open a menu, rewrite a sign, register a queue sign).
- `on_owner_lost`: `remove` restores vanilla behavior when the node dies (magic's wand rule); `keep` fails closed (region protection).
- Example rules from the extensions:
  - magic: right-click with `magic:wand` → cancel + emit; damage × `protection_multiplier` while player data `protection_until` > game time.
  - game-orchestrator: sign edit with first line `[Queue] …` or `[Kit] …` and permission `orchestrator.sign` → cancel + emit; right-click on a registered sign position → cancel + emit.
  - admin: region protection through `World::may_interact` (`steel-core/src/world/properties.rs:121`).
  - food-rules: exhaustion gain → cancel while its game rule is `false`.

### Content
- During startup each node calls `content/register` with typed definitions, then `content/done`. Steel waits with a timeout; a required node that fails aborts startup.
- Initial kinds: game rules (key, type, default) and items (key, components, a vanilla stand-in item).
- Vanilla clients cannot decode new item ids: every custom item is sent as its vanilla stand-in with components, and its look comes from a server resource pack. That needs its own plan before P9.
- Content is fixed for the server's lifetime. A node restarted later must send identical content, or it is rejected.
- Behavior is not content: what an item does comes from rules plus the node.

## Startup
```
spawn nodes (dependency order)
  → content/register … content/done        (registries still open)
  → registries freeze
  → worlds load
  → nodes push rules, commands, suggestion sets
  → node/ready
  → player login opens once every required node is ready
```
A required node that misses a deadline aborts startup. Optional nodes may join late; their rules and commands apply from that moment.

## Supervisor
- Spawns each node with `STEEL_NODE_NAME`, `STEEL_GRAPH_LOCATOR`, `STEEL_NODE_PARAMS` (JSON), `STEEL_NODE_DATA_DIR` and, on Windows, the auth token.
- Restart backoff: exponential from 1 s up to 60 s, reset after 5 minutes without a crash.
- Exit code 78 (`EX_CONFIG`) is fatal: no restart, and for a required node it aborts startup. This keeps "invalid config stops the extension" from becoming a restart loop.
- Shutdown: publish `server/stopping`, wait 10 s, send SIGTERM, wait 5 s, send SIGKILL. All of this happens before `save_and_shutdown` (`run_loop.rs:94`).

## Architecture
```
steel (bin) ── wires everything; cargo feature `graph` (default on)
 ├─ steel-graph   (new) Zenoh session, event bridge, services, actions, supervisor, rule + content intake
 │    ├─ steel-core   event sink, native rule evaluation, ServerJob queue (no zenoh/prost deps)
 │    └─ steel-msgs   (new) proto/*.proto → prost types via protox
 └─ steel-node    (new) client lib: Node, pub/sub, services, actions, params, rules, content; examples/greeter; bin steel-ctl

extension repos: <ext>-msgs (contract protos) + <ext> node binary
```

## Host capabilities
Server features the extensions need regardless of transport. They are core Steel work, each reviewed against vanilla where it is gameplay-visible.

| Capability | Needed by | Phase | Current state |
|---|---|---|---|
| Runtime world create/remove | world-cloner, arena-manager, minigame | P4 | Missing: `Server.worlds: WorldMap` is a plain field (`steel-core/src/server/mod.rs:500`), `WorldMap::insert` takes `&mut self` (`server/worlds.rs:100`) |
| RAM templates + clone | world-cloner, arena-manager, spleef | P4 | Missing |
| Temporary domains + retirement | minigame, arena-manager | P4 | Missing. Domains and switching exist (`queue_domain_switch`, `server/world_changes.rs:457`) but only to existing domains |
| Player readiness after a domain/world change | arena-manager, minigame | P4 | To verify |
| Teleport, game mode, action bar | arena-manager, spleef | P5 | Teleport job exists (`server/jobs/teleport.rs`); the rest to verify |
| Inventory snapshot/restore (lossless) | game-orchestrator, arena-manager | P5 | To verify |
| Death/respawn events, respawn-screen handling | arena-manager | P5 | To verify (arena-manager open point R6) |
| Sign text read/write | game-orchestrator | P6 | To verify |
| Holograms | stats-visualizer | P7 | `TextDisplay` entity exists (`entity/entities/objects/technical/display/text_display.rs`); handle service missing |
| Bots (server-controlled players) | spleef, minigame | P8 | Missing |
| Block-region snapshot | spleef | P8 | Missing as a service |
| Player data with atomic updates | magic | P9 | To verify |
| Menus | magic | P9 | `open_menu` exists (`player/player_inventory/player_handlers.rs:550`) |
| Projectiles with impact events | magic | P9 | Projectile entities exist (arrow, throwable, fireball in `entity/projectile/`); impact events missing |
| Custom items with vanilla stand-in + resource pack | magic | P9 | Missing |
| Extension game rules | food-rules | P9 | `GameRuleRegistry::register` exists (`steel-registry/src/game_rules.rs:306`) |

## Phases (PvP stack first)
Each phase ends with a working extension where possible.

| Phase | Scope | Unblocks |
|---|---|---|
| P1 | Greeter end-to-end: steel-msgs, event sink with envelope + gap marker, Zenoh bridge, `steel-node` minimum, `send_chat`, supervisor (depends, required, ready gate, data dir, exit 78, backoff, shutdown) | Transport proven |
| P2 | Node API: publishers, service servers, params, `describe`, snapshot services + gap resync, `steel-ctl` basics | Node ↔ node contracts |
| P3 | Commands: typed tree, `executes_suspended` execution, suggestion sets, `permission/check` | Admin commands of every extension |
| P4 | Actions + runtime RAM worlds, templates, temporary domains, transfers, retirement | **world-cloner** |
| P5 | Player events (death, respawn, quit) + services (teleport, game mode, inventory snapshot/restore, action bar) + `server/tick` | **arena-manager** |
| P6 | Rules engine (sign edit, block interact, region protection) + sign text service | **game-orchestrator** |
| P7 | Holograms + world load/unload events | **stats-visualizer** |
| P8 | Bots + block-region snapshot | **minigame**, **spleef** |
| P9 | Content requests (game rules, items + stand-in + resource pack), player data, damage/interact rules, menus, projectiles | **magic**, **food-rules** |

## Extension coverage
| Extension | Old host capability | Covered by |
|---|---|---|
| world-cloner | `load_template`, `clone_world`, `create_world`, `remove_world`, `operation_status` | P4 host features + Actions |
| | Commands, config, data dir | P3, supervisor |
| arena-manager | `on_death`, `on_quit`, `on_respawn`, `on_server_tick` | P5 events with `{tick, seq}`, `server/tick` |
| | Teleport, game mode, `restore_inventory`, action bar, `player_ready` | P5 services, P4 readiness |
| | world-cloner + minigame lifecycle services | world-cloner node contract; transfers/retirement as Steel Actions |
| | `MatchFinished` / `MatchFailed` actions | Topics in `arena-manager-msgs` |
| game-orchestrator | `on_sign_change`, `on_interact_with` (cancellable) | P6 rules (cancel + emit) + sign text service |
| | `inventory_snapshot`, `has_permission` | P5 service, `permission/check` |
| | `scheduler::run_later`, `current_tick` | `server/tick` or node-local timers |
| | `MatchResult`, `games/v1` | Topic + service in `game-orchestrator-msgs` |
| stats-visualizer | Holograms, `on_world_load/unload` | P7 |
| | Command suggestions | P3 suggestion sets |
| minigame | Temporary worlds/domains, `switch_domain`, `player_ready` | P4 Actions |
| | Stateful `DynRoom` | Room id + services + phase topic |
| | Bots | P8 |
| spleef | Terrain generators | Templates (P4) |
| | `control_bot`, block reads | P8 `BotInput` topic + block-region snapshot |
| | Frozen ticks | `server/tick` frozen flag |
| magic | `subscribe_interact`, `subscribe_damage` (cancel/modify) | P9 rules |
| | `register_item`, HUD sprites, pack assets | P9 content requests + resource pack |
| | Menus, projectiles, player data, effects | P9 services |
| food-rules | `register_food_exhaustion_rule` | P9 game rule content request + exhaustion rule |

## Existing pieces to reuse
- **Inbound requests:** the `ServerJob` trait and `ServerJobQueue::spawn` (`steel-core/src/server/jobs/mod.rs:61,124`), through the public `Server.jobs` field (`server/mod.rs:533`). `FnServerJob` is `pub(crate)`, so steel-graph implements its own job types.
- **`send_chat`:** `Server::broadcast_system_chat` (`server/broadcasting.rs:13`) and `Player::send_message` (`player/chat/mod.rs:571`).
- **Target lookup:** `Server::get_players` (`server/player_lifecycle.rs:429`).
- **Event hook sites:**
  - join: `server/player_admission.rs:307`
  - leave: `server/player_admission.rs:543` and `:595`
  - chat: `Player::handle_chat` (`player/chat/mod.rs:502`), after validation
- **Node commands:** `executes_suspended` (`command/api.rs:203`).
- **Domains:** `queue_domain_switch` (`server/world_changes.rs:457`) and the domain switch job (`server/jobs/domain_switch.rs`).
- **Startup/shutdown:** `run_server` (`steel/src/main.rs:309`), the root `CancellationToken` and `TaskTracker`, and `save_and_shutdown` (`run_loop.rs:94`).
- **Config:** follow `steel/src/config/mod.rs:78` (`load_or_create`, `deny_unknown_fields`). Defaults and schemas go in `package-content/`.
- **Tests:** `test_server_with_worlds_and_config` (`steel-core/src/server/mod.rs:201`, behind the `test-framework` feature).
- **Messages** use `BlockRef` + properties, never a raw `BlockStateId`.

## Risks and Mitigations
| Risk | Impact | Mitigation |
|---|---|---|
| Zenoh compile time and dependency tree | Med | Cargo feature `graph`; steel-core stays free of zenoh |
| Hook calls alter gameplay | High | Events are read-only after the fact; in-tick changes only through rules; tests around each hook and rule site |
| Runtime `WorldMap` mutation is an architecture change | High | Decide the design at the start of P4, before any world-cloner work |
| Rules vocabulary grows without bound | Med | Add filters/actions only for a named extension need, per phase |
| Startup blocked on slow or broken nodes | Med | Deadlines per stage; only `required` nodes block; exit 78 is fatal |
| Custom items on vanilla clients | Med | Vanilla stand-in on the wire + resource pack; separate plan before P9 |
| Any local process could command the server | High | Socket mode 0600; Windows token auth; remote access opt-in with TLS + ACL |
| High-volume topics (blocks, tick, bot state) | Med | Publish only while subscribed (Zenoh matching status); Zenoh shared memory later |

## Open Questions
- Design of runtime `WorldMap` mutation (decide at P4).
- Exact rule filters and actions per phase.
- Item stand-in mapping and resource-pack plan (before P9).
- Multi-server namespacing.
