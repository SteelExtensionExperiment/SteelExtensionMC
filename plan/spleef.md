# Extension: spleef

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crate `spleef/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).
> Dependencies: [minigame](minigame.md) (room service) and its contract crate `minigame-api`.

## Purpose
A complete minigame. Spleef supplies the lobby and arena maps (custom terrain generators), commands, timers, bots with simple AI, and game rules. The room, world and transfer lifecycle comes from the Minigame room service.

## Dependencies
| Kind | What |
|---|---|
| Hard dependency | `minigame` (`minigame:rooms/v1`), loaded first through `depends: ["minigame"]` |
| Contract crate | `minigame-api` |

## Behavior
- **Room:** one room, with 2–8 contestants (`players`, default 4).
  - `/spleef join` creates the room if needed and joins its predefined quartz lobby.
  - On arrival a player is set to Adventure mode with an empty inventory and gets a welcome message.
- **Bots:**
  - Empty slots fill with visible server-controlled players. Additional humans replace bots while the lobby countdown runs.
  - Bots need no accounts or client connections and use no connection slots, so a solo server can keep `max_players = 1`.
- **Lobby countdown** (`lobby_seconds`), then the arena:
  - A fresh arena world is created in the same temporary domain.
  - Each contestant is transferred (with a 30 s transfer timeout), teleported to a start position, given a diamond shovel and set to Survival.
- **Round** (`round_seconds`):
  - Players mine snow under their opponents. Falling below the arena eliminates the player: they become a Spectator and are teleported.
  - The last contestant wins. On time-out with several players left, the round is a draw.
- **Bot AI:** bots use normal server collision, gravity, tool reach, mining speed and item drops. The AI walks on the remaining snow, reads blocks to find a path, and digs near opponents by driving bot inputs (movement and controls).
- **End** (`ending_seconds`):
  1. Players return to their original domain and bots leave.
  2. The host retires the temporary domain and releases both worlds.
  3. A new join creates a new domain identity with untouched maps.
- **Leaving:** `/spleef leave` returns the player to their original domain and restores its saved state. Leaving an empty room cleans it up, including a lobby that is still being prepared.
- **Frozen ticks:** the countdown and the AI pause while ticks are frozen.
- **Persistence:** everything about the game is RAM-only. Normal worlds are unchanged.
- **Errors:** an error in the tick stops the game and begins returning everyone.

## Commands and permissions
| Command | Permission |
|---|---|
| `/spleef join\|leave\|status` (player command `spleef:spleef`) | `spleef.command.spleef`: allowed by default, explicit denials respected |

`status` reports the room phase and the number of human players.

## Configuration
In the extension's `[extensions.config]` (or `config.toml`):
```toml
lobby_seconds = 20
round_seconds = 180
ending_seconds = 5
players = 4      # 2–8
seed = 0
```

## Content it registers
- Terrain generators `spleef:lobby` and `spleef:arena`, both with the dimension type `minecraft:overworld` and the biome `minecraft:plains`. They produce a quartz lobby and a snow arena floor (`FLOOR = 64`, `RADIUS = 16`).
- Materials are resolved at init, after the registries freeze (`default_block_state`).

## Host capabilities used (old API)
- **Registration in `pre_init`:** `register_commands` (`register_player_command` with literal actions), `register_generator_registration` (`register_terrain_generator` with a `Terrain` callback that writes blocks per chunk), `register_server_tick`.
- **Players:** `players()` snapshot (`PlayerInfo` with world and position), `is_connected`, `set_game_mode`, `clear_inventory`, `equip_item`, `teleport`, `message`.
- **World:** `block(world, pos)` reads, for the AI.
- **Bots:** spawned and despawned through the room. `control_bot(id, BotInput / PlayerControls)` drives them every tick.
- **Through minigame:** temporary domain and worlds, transfers, retirement.
- **Commands:** `reply`, `player()` of the sender.

## Notes for the API design round (not decisions)
- **World generation must be in-process:** terrain generator callbacks run in the generation pool per chunk. This belongs to the in-process / native track, not to Zenoh nodes.
- **Bot AI ticks every tick** with block reads and input control. Out of process, that is a 20 Hz control loop over the bus (a ROS2-style controller node, which is plausible), or the AI runs server-side.
- Game logic (phases, timers, elimination) fits a node if it gets: a player state topic (position, world, connection), services for game mode, inventory, equip, teleport and message, and room/phase events from minigame.
