# Extension: game-orchestrator

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crates `game-orchestrator/` and `game-orchestrator-api/`, spec `game-orchestrator/specs/001-game-orchestrator/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
The central control of a PvP tournament that runs for a few hours. Players queue per game type, by command or by sign, and choose a kit per game type. When a queue is full, the orchestrator asks [arena-manager](arena-manager.md) for a match. Results are forwarded as `MatchResult` to consumers such as [stats-visualizer](stats-visualizer.md).

## Dependencies
| Kind | What |
|---|---|
| Hard dependency | `arena-manager`: calls its service `arena-manager:match/v1` |
| Listens to | arena-manager actions `MatchFinished` / `MatchFailed`, which require no dependency |
| Contract crates | `game-orchestrator-api` (its own), `arena-manager-api` |
| Host capability | Item/inventory snapshot (host spec 007, `InventorySnapshot`) |

The dependency rule is that cross-extension dependencies stay acyclic. Calls go *down* through services, and results come *up* through hook actions.

## Behavior
- **Game types:** a unique name, a player count N ≥ 2, an enabled flag and an ordered list of kits. They are persisted, and created or changed by command (or by editing the file while the server is stopped).
- **Kits:** a snapshot of an administrator's whole inventory (slots 0–40) and game mode. To edit one: `kit load` replaces the administrator's inventory (with a one-line warning), they change it, also possible with `/invsee` on a helper, then `kit save` again.
- **Kit choice:** per player UUID and game type, made at a `[Kit]` sign and persisted. A game type with exactly one kit selects it automatically. Joining without a valid kit is refused with a warning. Changing kit while queued keeps the queue position.
- **Queues:**
  - Memory only, one queue per game type.
  - A player is in at most one queue; joining another moves them. A player in a running match cannot queue.
  - When a queue holds N players, the first N (oldest first) are sent as one match request, each with their chosen kit, and are marked "in match".
  - Leaving the queue: `/queue leave`, disconnect, or entering a match.
- **Retries:** a request rejected with the text `no capacity` keeps the players at the front of the queue and is retried every `retry_interval_ticks`. Any other rejection, or a failure after acceptance, tells the players and re-queues them at the front, except players who have left.
- **Signs:**
  - First lines `[Queue] <gametype>` or `[Kit] <gametype> <kit>`.
  - Registered from the sign-edit event by world and position (needs permission `orchestrator.sign`), then rewritten to plain text.
  - Right-click acts as `/queue join` or as choosing the kit.
  - Editing a registered sign to other text unregisters it; `sign list` / `sign remove <id>` manage them.
  - Unknown game type or kit: the edit is refused with a message.
- **Access control:**
  - A global open/closed switch, which is persisted and closed after the first start.
  - Timed sessions: `open [hours]` closes automatically (bounded by `max_session_hours`); without hours it stays open until `close`.
  - A per-game-type enable flag.
  - On-behalf matches: `match <gametype> <player>...` bypasses open/closed and the queue, but not the disabled flag, and needs a chosen kit for each player.
  - When queuing closes or a game type is disabled, queued players are removed with a message, and running matches finish.
- **Results:** on `MatchFinished` the players are freed, and `MatchResult` (won / lost / draw per participant) is emitted once, after the orchestrator's lock is released. A `MatchFailed` produces no result: the US1-8 re-queue rule applies.
- **Threading:** all state changes happen on the tick thread and nothing blocks. Timers use the host scheduler.

## Commands and permissions
| Command | Permission |
|---|---|
| `/queue`, `/queue join <gametype>`, `/queue leave` | `orchestrator.queue` (allowed by default) |
| `/orchestrator gametype create\|players\|enable\|disable\|remove` | `orchestrator.gametype` |
| `/orchestrator gametype list` | `orchestrator.list` |
| `/orchestrator kit save\|load\|remove` | `orchestrator.kit` |
| `/orchestrator kit list`, `status`, `queues` | `orchestrator.list` |
| `/orchestrator open [hours]`, `close` | `orchestrator.session` |
| `/orchestrator match <gametype> <player>...` | `orchestrator.match` |
| `/orchestrator sign list\|remove <id>` | `orchestrator.sign` |

`/queue` shows the player's own game type, position, N and kit, or, if they are not queued, the enabled game types with their queue sizes. `status` shows open/closed, time left, every game type (enabled, N, kits, queue size) and running matches.

## Configuration and data
- `config.toml`: `retry_interval_ticks = 40`, `max_session_hours = 24`.
- Data directory: `gametypes.toml`, `signs.toml`, `choices.toml`, `state.toml`. A corrupt file refuses to start the extension, and the message names the file and the cause.
- Not persisted: queues and matches.

## Contract it provides (`game-orchestrator-api`)
- Service `game-orchestrator:games/v1`: `game_types(server) -> Vec<String>`. All names, enabled or not.
- Action `game-orchestrator:match_result/v1`: `MatchResult { game_type, participants: [Participant { uuid, name, outcome: Won|Lost|Draw }] }`.
  - Emitted once per finished match, never for failed ones.
  - Dispatch is synchronous, so it is emitted only after releasing every lock.

## Host capabilities used (old API)
- **Lifecycle:** `pre_init` hooks, `init` with `context.config()` and `context.data_directory()`.
- **Events:**
  - `on_commands`
  - `on_quit` (Monitor)
  - `on_interact_with` (Normal, cancellable): right-click on a sign, checking action, hand, world and position
  - `on_sign_change` (Normal): read lines, `set_line`, cancel
- **Cross-extension:** `services::register::<DynGames>`, `services::get` (arena-manager), `add_action::<MatchFinished/MatchFailed>`, `do_action(MatchResult)`.
- **Scheduler:** `scheduler::run_later`, `scheduler::current_tick` (session expiry, capacity retries).
- **Players:** `player_by_uuid`, `player_by_name`, `player_name`, `has_permission`, `send_message` (JSON text), `send_legacy`.
- **Inventory:** `inventory_snapshot(player)` and `restore_inventory(player, &snapshot)`, which also applies the game mode.
- **Commands:** builder with literals, string and integer arguments, per-node permissions, and the player or console sender.

## Notes for the API design round (not decisions)
- This is mostly coordination logic. It fits an out-of-process node, **except** the sign right-click and sign-edit handlers. Those cancel or rewrite an in-flight event, which needs sync handling or a declarative rule.
- It needs extension ↔ extension **services** (request/response) and **actions** (fan-out events). These map naturally to Steel Graph services and topics.
- It needs a timer/scheduler, persistent per-extension data, inventory snapshot/restore as a server service, permission checks, and command registration from an extension.
- Inventory snapshots must be lossless (all item components), or kits differ from the source inventory (spec O1).
