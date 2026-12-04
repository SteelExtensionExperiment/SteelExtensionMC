# Extension: arena-manager (dependency of game-orchestrator)

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crates `arena-manager/` and `arena-manager-api/`, spec `arena-manager/specs/001-arena-manager/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
Runs matches in arenas. It owns the arenas per game type, a match state machine, a limit on the number of arena worlds, and cleanup. Worlds are cloned through [world-cloner](world-cloner.md). Players are moved through [minigame](minigame.md)'s lifecycle service. Results go up to [game-orchestrator](game-orchestrator.md) as hook actions.

## Dependencies
| Kind | What |
|---|---|
| Hard dependencies | `world-cloner` (`world-cloner:clone/v1`), `minigame` (`minigame:lifecycle/v1`) |
| Contract crates | `arena-manager-api` (its own), `world-cloner-api`, `minigame-api` |
| Host capabilities | Inventory snapshot (spec 007), world templates (spec 005) |
| Must not depend on | game-orchestrator. Game types are opaque names here, and kits arrive with each request |

## Behavior
- **Arena:** one match at a time, with N ordered player slots and one spawn point (position, yaw, pitch) per slot, starting at slot 1.
  - An arena is *complete* when its slots are contiguous from 1 and N ≥ 2. Only complete arenas are used.
  - A request is matched to an arena whose slot count equals the player count.
- **Shared maps:** an arena configuration is saved once per game type and applies to every world cloned from that game type's template.
  - Spawn points are stored as coordinates only, with no world key. The administrator stands in a copy of the map to set them.
  - One cloned world holds the arenas of every game type that uses the same template.
- **Lobby:** one location plus a game mode, set by command.
- **Starting a match:**
  - The arena is reserved synchronously on the tick thread, so two requests cannot take the same arena.
  - If a free arena exists in a loaded world, it is used. Otherwise, if under `max_worlds` (worlds still being created count), a world is cloned into a **new temporary domain** and the players are moved once it is ready. Otherwise the request is rejected with `no capacity`; the caller retries.
  - Synchronous refusals: unknown game type, no complete arena for the player count, a player offline or already in a match, template not ready, no capacity.
- **Placing a player:**
  1. Transfer through minigame lifecycle.
  2. Wait for the player to be ready (`player_ready_timeout_seconds`).
  3. Restore the kit with `restore_inventory`, which sets the game mode, clears the inventory and gives the items.
  4. Teleport to the slot's spawn point.
- **During play:**
  - A death sends the player to the lobby at once, recorded as *lost*.
  - A disconnect counts as *lost*.
  - Deaths in the same tick are resolved together: if every remaining player dies, it is a *draw*.
  - The last player standing sees an on-screen countdown (action bar, once per second, `winner_return_delay_seconds`) and is then moved to the lobby, recorded as *won*.
  - Death or disconnect before the match is Running cancels it, and it is reported as `MatchFailed`.
- **Cleanup:**
  - After the winner leaves, the arena is released.
  - A world with no running match is removed through world-cloner, and then its emptied domain is retired through minigame.
  - A failed removal is logged and retried. The world does not count as free meanwhile.
- **States:** `Preparing` (waiting for the world) → `Starting` (placing players) → `Running` → `Ending` (winner countdown).
- **Persistence:** matches are memory only; RAM worlds vanish on stop.

## Commands and permissions
| Command | Permission |
|---|---|
| `/arena create <gametype> <arena>` | `arena.create` |
| `/arena remove <gametype> <arena>` (refused while a match runs in it) | `arena.remove` |
| `/arena spawn set <gametype> <arena> <slot>` (player only, uses the sender's position and rotation) | `arena.spawn` |
| `/arena spawn remove <gametype> <arena> <slot>` | `arena.spawn` |
| `/arena spawn list <gametype> <arena>`, `/arena list` | `arena.list` |
| `/arena template <gametype> <template>` (validated against world-cloner templates) | `arena.template` |
| `/arena matches` | `arena.matches` |
| `/arena lobby set <survival\|creative\|adventure\|spectator>` (player only) | `arena.lobby` |

## Configuration and data
- `config.toml`: `max_worlds = 4` (≥ 1), `winner_return_delay_seconds = 10`, `player_ready_timeout_seconds = 15`. An invalid value stops the extension.
- `arenas.toml` in the data directory holds the arenas, spawns, lobby and the template per game type. It is written by commands atomically (temporary file, then rename). A corrupt file stops the extension.

## Contract it provides (`arena-manager-api`)
- **Service `arena-manager:match/v1`** (`Matches`, called on the tick thread, never blocks):
  - `start_match(StartRequest { game_type, players: [PlayerEntry { uuid, kit: InventorySnapshot }] }) -> Result<MatchId>`
  - `matches() -> [MatchInfo { id, game_type, arena, world, state, players: [{ uuid, alive }] }]`
  - `game_types() -> [String]`
  - `can_host(game_type, players) -> bool`
- **Action `arena-manager:match_finished/v1`:** `MatchFinished { id, game_type, participants: [{ uuid, name, outcome: Won|Lost|Draw }] }`.
- **Action `arena-manager:match_failed/v1`:** `MatchFailed { id, game_type, message }`. Not a result.
- Actions are emitted only after releasing every lock, because a listener may call `start_match` again.

## Host capabilities used (old API)
- **Events (all Monitor priority, observe only):** `on_death`, `on_quit`, `on_respawn`, `on_server_tick`, `on_commands`.
- **Cross-extension:** `services::register::<DynMatches>`, `services::get` (world-cloner, minigame), `hooks::do_action`.
- **Players:**
  - `player_by_uuid`, `player_name`, `is_connected`
  - `player_ready` (resident after a domain switch)
  - `player_location`, `teleport_to(location)`
  - `set_game_mode`, `restore_inventory(snapshot)`
  - `send` / `send_action_bar`
- **Async host operations:** `Operation` + `operation_status` polled on later ticks (clone/remove world), and `TemplateState`.
- **Persistence:** `context.config()`, `context.data_directory()`.

## Open points from the original spec
- How a dead player leaves the respawn screen (research R6). This may need a host change.
- Where the native integration test lives.

## Notes for the API design round (not decisions)
- Observe-only events (death, quit, respawn, tick) and service calls make this a good fit for an out-of-process node.
- It needs **long-running server operations** with a polled status, such as world clone and remove. These map to ROS2 **actions** (goal → feedback → result), or to a service plus a status topic.
- It needs per-player server operations as services: teleport, game mode, inventory restore, action-bar message, and readiness after a world/domain change.
- Draw detection needs "all deaths of one tick", so events must carry the tick number or arrive batched per tick.
