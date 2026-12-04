# Extension: minigame (dependency of spleef and arena-manager)

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crates `minigame/` and `minigame-api/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
A shared foundation for minigames. It manages **temporary domains** with a lobby and an arena world, human membership up to a capacity, bots, player transfers, and restoring players to their original domain before the temporary worlds are retired. It provides two services:
- `minigame:rooms/v1`: complete rooms, used by [spleef](spleef.md).
- `minigame:lifecycle/v1`: transfers and domain retirement only, for games that manage their own worlds, like [arena-manager](arena-manager.md).

## Dependencies
None besides the host. It needs host support for temporary worlds and domains, domain switching, bots and `Operation`s.

## Behavior

### Rooms (`minigame:rooms/v1`)
- `Rooms::create(RoomDefinition { domain_prefix, capacity, lobby: WorldDefinition, arena: WorldDefinition })` allocates an idle room. A `WorldDefinition` is a generator key plus `WorldSettings`.
- The first successful `Room::join` requests a **new temporary domain** and creates the lobby world in it with `create_temporary_world(key, generator, settings, primary)`, which returns an `Operation`.
- **Phases:** `Idle → PreparingLobby → Lobby → PreparingArena → Arena → Returning → Retiring → Closed`. Game-specific phases belong to the caller.
- **Driving the room:** the consumer calls `Room::tick(server, players_snapshot)` once per server tick. It advances world operations and membership, and returns a `RoomUpdate { phase, arrivals }` listing the players who finished loading the lobby on that tick.
- **Membership:**
  - Humans up to capacity, as members with `arrived` and `leaving` flags.
  - `leave` returns a player to their original domain.
  - Joining from another temporary domain is rejected.
  - The room closes when every human leaves or disconnects.
- **Arena:** `start_arena` closes admissions and creates the arena world. `enter_arena(player)` queues a transfer once and reports when the actor is ready in the arena.
- **Bots:** `spawn_bot(name, position)` adds a server-controlled player in the lobby; `despawn_bot` removes it. Bots are included in automatic cleanup.
- **Closing:** `close` stops admissions and returns players. The caller keeps ticking until `Closed`, so pending operations, returns and world cleanup can finish.

### Lifecycle (`minigame:lifecycle/v1`)
- `transfer(player, &mut Transfer, Destination, current_world)` requests a move at most once and reports `Pending`, `Queued` or `Arrived`.
  - A `Destination` is a `Domain`, a `World`, or a `WorldSpawn` (which forces the spawn even if the player is already in that world).
  - The caller passes the player's current world only when the player is loaded there, and decides when to stop waiting.
- `retire_domain(domain, &mut Option<Operation>)` starts or polls retirement (`destroy_temporary_domain`) and returns `true` when done. A failed operation is cleared so the next call retries.
- Helpers `Transfer::advance_with` and `advance_retirement` are host-free, so their logic can be unit-tested.

### Storage model
- World chunks, level data, scoreboards, command storage and minigame player state of temporary domains stay in **RAM**.
- Normal player state is saved through the existing domain switch. A player who disconnects mid-match reconnects to their last *lasting* domain.
- Temporary routes keep only retired identity markers, so late async saves cannot write game state to disk.

## Contract it provides (`minigame-api`)
- `ROOMS = "minigame:rooms/v1"`: the `Rooms` and `Room` traits (above), with `RoomPhase`, `Member`, `RoomUpdate`, `RoomDefinition` and `WorldDefinition`.
- `LIFECYCLE = "minigame:lifecycle/v1"`: the `Lifecycle` trait, with `Destination`, `Transfer`, `TransferProgress`, `domain_of`, `advance_retirement`.
- Resolved with `minigame_api::rooms()` / `lifecycle()` during init, using Steel's ABI check. Consumers declare `depends: ["minigame"]`.

## Host capabilities used (old API)
- **Temporary worlds and domains:** `create_temporary_world`, `destroy_temporary_domain`, `domain_is_temporary`.
- **Player movement:** `switch_domain(player, domain)`, `select_world(player, world)`, `player_ready(player)`, `is_connected`, `players()` (a snapshot of `PlayerInfo` with the world).
- **Bots:** `spawn_bot(world, name, position)`, `despawn_bot`.
- **Operations:** `operation_status(Operation)`.
- **Services:** `services::register` for both contracts. The rooms are stabby `dynptr` objects owned by the consumer, which keeps calling methods on them.

## Notes for the API design round (not decisions)
- Its contract hands out **stateful objects** (`DynRoom`) that the consumer drives every tick. Over a message bus this becomes either a room id plus services and a phase topic, or the room logic moves into the server.
- Temporary domains, RAM-only worlds, domain switching, readiness and bots are **host capabilities**. Steel needs them as server features regardless of the extension model.
- Per-tick driving (`Room::tick` with a player snapshot) assumes in-process calls on the tick thread. Out of process, it inverts to the server publishing player/world state and phase changes, while the node sends commands.
