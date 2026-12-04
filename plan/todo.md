# Todo: Steel Graph (ROS2-style Extension API)

Concept and decisions: [`plan.md`](plan.md). Phase 1 is detailed below. Later phases are placeholders that get detailed when we reach them.

## Phase 1: Greeter end-to-end

### Task 1: `steel-msgs` crate
**Description:** New workspace crate with `proto/steel/{graph,player,chat}.proto`:
- `graph`: the event envelope (`tick`, `seq`) and the gap marker.
- `player`: PlayerJoined, PlayerLeft.
- `chat`: ChatMessage, SendChatRequest/Response (text as a vanilla JSON text component).

`build.rs` compiles the protos with `protox` + `prost-build`, so no system `protoc` is needed. The generated code goes to `OUT_DIR` and is never committed. The crate also embeds a `FileDescriptorSet` for `describe` and tooling.

**Acceptance criteria:**
- [ ] `cargo check -p steel-msgs` succeeds on a machine without `protoc`.
- [ ] The generated types are reachable as `steel_msgs::player::PlayerJoined` etc.

**Verification:** `cargo check -p steel-msgs`, `cargo clippy -p steel-msgs`

**Dependencies:** None
**Files likely touched:** `Cargo.toml`, `steel-msgs/{Cargo.toml,build.rs,src/lib.rs}`, `steel-msgs/proto/steel/*.proto`
**Estimated scope:** S

### Task 2: Core event hook in steel-core
**Description:** Add a transport-free `ServerEvent` enum (PlayerJoined, PlayerLeft, ChatMessage) with native types. Add an optional sink on `Server`: a bounded tokio mpsc used with `try_send`. Each event is wrapped with the current tick and a global sequence number. When the queue is full, the event is not sent and the sink records the first lost `seq`; once there is room again, a gap marker carrying it is sent before the next event. The capacity is a named const. Emit at:
- `server/player_admission.rs:307` (join)
- `server/player_admission.rs:543` and `:595` (leave)
- `player/chat/mod.rs` `handle_chat`, after validation

Emission is read-only and never changes control flow.

**Acceptance criteria:**
- [ ] With no sink attached, behavior is unchanged and nothing is allocated per event.
- [ ] With a sink attached, events arrive in order with increasing `seq` and the correct tick.
- [ ] A full queue never blocks the tick; the consumer then receives a gap marker with the first lost `seq` before the next event.

**Verification:** `cargo test -p steel-core` (new tests next to the event module), `cargo check -p steel-core`

**Dependencies:** None
**Files likely touched:** `steel-core/src/server/mod.rs`, new `steel-core/src/server/events.rs`, `server/player_admission.rs`, `player/chat/mod.rs`
**Estimated scope:** M

### Task 3: steel-graph session + event bridge
**Description:** New crate `steel-graph` that opens an embedded Zenoh session listening on a Unix socket, with the socket file restricted to the server user. On Windows it listens on TCP 127.0.0.1 and requires a random per-start token through Zenoh auth. A bridge task on the main tokio runtime drains the core sink, converts each event (and gap marker) to protobuf and publishes it on `<ns>/topic/...`. The namespace is configurable and defaults to `steel`.

**Acceptance criteria:**
- [ ] An integration test with a raw Zenoh subscriber on a temp socket receives `player/joined` with its envelope after an event is pushed into the sink.
- [ ] The socket file is created with owner-only permissions.

**Verification:** `cargo test -p steel-graph`

**Dependencies:** Tasks 1, 2
**Files likely touched:** `steel-graph/{Cargo.toml,src/lib.rs,src/session.rs,src/events.rs}`, `Cargo.toml`
**Estimated scope:** M

### Task 4: `steel-node` minimum client
**Description:** Rust client library with `Node::new(name)` (which declares a liveliness token), `create_subscription::<T: prost::Message>` and `create_client` for services. It reads `STEEL_NODE_NAME`, `STEEL_GRAPH_LOCATOR`, `STEEL_NODE_DATA_DIR` and the optional auth token from the environment. Subscriptions expose the envelope and report gaps. Includes `node/ready` and a plain-text helper for JSON text components.

**Acceptance criteria:**
- [ ] Task 3's integration test is rewritten on top of `steel-node`.
- [ ] Node liveliness is visible through a Zenoh liveliness query.

**Verification:** `cargo test -p steel-graph -p steel-node`

**Dependencies:** Tasks 1, 3
**Files likely touched:** `steel-node/{Cargo.toml,src/lib.rs,src/node.rs,src/subscription.rs,src/client.rs}`
**Estimated scope:** M

### Task 5: `send_chat` service
**Description:** A Zenoh queryable on `<ns>/srv/chat/send` decodes `SendChatRequest` (an optional target UUID plus a JSON text component) and spawns a steel-graph `ServerJob`. The job broadcasts or sends a targeted system message, then replies through a oneshot. A job cancelled during shutdown replies with an error.

**Acceptance criteria:**
- [ ] A node call delivers the message on `test_server_with_worlds_and_config`, and the reply reports success.
- [ ] An unknown target player or invalid text returns an error reply instead of failing silently.
- [ ] The request is applied in the job phase, not on the Zenoh task.

**Verification:** `cargo test -p steel-graph`

**Dependencies:** Tasks 3, 4
**Files likely touched:** `steel-graph/src/services/{mod.rs,chat.rs}`
**Estimated scope:** M

### Task 6a: Supervisor + `config/extensions.toml`
**Description:**
- Load `config/extensions.toml` following the `load_or_create` / `deny_unknown_fields` pattern, with defaults and a schema in `package-content/`. Per node: command, `depends`, `required`, restart policy, initial params.
- Spawn nodes in dependency order with `STEEL_NODE_NAME`, `STEEL_GRAPH_LOCATOR`, `STEEL_NODE_PARAMS` (JSON), `STEEL_NODE_DATA_DIR` (`extensions/<name>/`, created if missing) and the Windows token.
- Restart policy `never|on-failure|always`, exponential backoff 1 s → 60 s, reset after 5 minutes without a crash.
- Exit code 78 is fatal: no restart.
- Shutdown: publish `server/stopping`, wait 10 s, SIGTERM, wait 5 s, SIGKILL, all before `save_and_shutdown`.
- Wire it into `steel/src/main.rs` behind the `graph` feature (on by default).

**Acceptance criteria:**
- [ ] A dependency cycle or unknown `depends` entry is rejected at load with a message naming the node.
- [ ] A killed node is restarted according to its policy and backoff; a node exiting with 78 is not.
- [ ] After Ctrl-C, no child processes are left over.

**Verification:** `cargo test -p steel-graph` (config + backoff logic), then `cargo run` with a test node, `kill <pid>`, Ctrl-C, `pgrep` (should be empty)

**Dependencies:** Tasks 3, 4
**Files likely touched:** `steel-graph/src/{supervisor.rs,config.rs}`, `steel/src/main.rs`, `steel/Cargo.toml`, `package-content/`
**Estimated scope:** M

### Task 6b: Ready gate + greeter example
**Description:**
- `node/ready` service: a node reports ready after it has set up its subscriptions (later also rules and commands).
- Player login opens only when every `required` node is ready. A required node that misses its deadline, or exits with 78, aborts startup.
- Greeter example in `steel-node/examples/`: subscribes to `player/joined`, calls `node/ready`, and calls `send_chat` on each join.

**Acceptance criteria:**
- [ ] With the greeter marked `required`, no player can log in before it is ready.
- [ ] Joining with a real client produces a greeting.
- [ ] A required greeter that exits with 78 aborts startup with a clear message.

**Verification:** `cargo run` with a greeter entry and a real client; a second run with the greeter forced to exit 78

**Dependencies:** Tasks 5, 6a
**Files likely touched:** `steel-graph/src/{supervisor.rs,services/node.rs}`, `steel-core/src/server/player_admission.rs`, `steel-node/examples/greeter.rs`
**Estimated scope:** M

### Checkpoint: Phase 1
- [ ] `cargo clippy -r --workspace --all-targets --all-features` is clean
- [ ] `cargo fmt --all --check` and `typos` pass
- [ ] The greeter works end-to-end (join → greeting)
- [ ] Review with the human before Phase 2

## Phase 2: Node API (to be detailed)
- [ ] Node publishers + service servers (node ↔ node)
- [ ] Parameters: declare/get/set/list, on-change, initial values from `extensions.toml`
- [ ] `describe` service with the node's `FileDescriptorSet`; `<ext>-msgs` crate convention
- [ ] Snapshot services (`players/list`, `worlds/list`) + gap resync in `steel-node`
- [ ] `steel-ctl` basics: node list, topic list/echo/pub, service list/call, param get/set

## Phase 3: Commands (to be detailed)
- [ ] Typed command tree from nodes, permission keys, tree resend
- [ ] Execution through `executes_suspended` (`command/api.rs:203`) with sender context
- [ ] Suggestion sets updated by nodes
- [ ] `permission/check` service

## Phase 4: Actions + runtime worlds → world-cloner (to be detailed)
- [ ] Decide the runtime `WorldMap` mutation design
- [ ] Minimal Actions (goal, status/result, cancel) on multi-tick `ServerJob`s
- [ ] RAM templates, clone/create/remove world, temporary domains + retirement, transfers + readiness

## Phase 5: Player events + services → arena-manager (to be detailed)
- [ ] Death, respawn, quit events
- [ ] Teleport, game mode, inventory snapshot/restore (SNBT items), action bar
- [ ] `server/tick` topic (on demand)

## Phase 6: Rules engine → game-orchestrator (to be detailed)
- [ ] Rule intake, per-rule `on_owner_lost`, evaluation in the tick
- [ ] Sign edit + block interact filters, cancel + emit; sign text service
- [ ] Region protection in `World::may_interact`

## Phase 7: Holograms → stats-visualizer (to be detailed)
- [ ] Hologram service on `TextDisplay`
- [ ] World load/unload events

## Phase 8: Bots → minigame, spleef (to be detailed)
- [ ] Bot spawn/despawn Actions, `BotInput` topic, bot state topic
- [ ] Block-region snapshot service

## Phase 9: Content → magic, food-rules (to be detailed)
- [ ] Plan for custom items on vanilla clients (stand-in + resource pack)
- [ ] Startup content requests (game rules, items) before the registry freeze
- [ ] Player data with atomic updates; damage/interact rules; menus; projectile impacts
