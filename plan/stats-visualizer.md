# Extension: stats-visualizer

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crate `stats-visualizer/`, spec `stats-visualizer/specs/001-stats-visualizer/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
Floating scoreboards (holograms) in the lobby. Each shows the top 5 players by wins for one game type, with their W/L ratio. Results and game types come from [game-orchestrator](game-orchestrator.md); this extension only displays them.

Status (per its README): implemented, but not yet run against a live server. Known gap: `<gametype>` is validated but not tab-completed, because a command suggester gets no `Server` in the old API.

## Dependencies
| Kind | What |
|---|---|
| Hard dependency | `game-orchestrator` (service `game-orchestrator:games/v1`, action `MatchResult`) |
| Contract crate | `game-orchestrator-api` |
| Host capability | Text holograms (host spec 006) |

## Behavior
- **Board content:**
  - The title is the game type.
  - Up to 5 lines of rank, name, total wins and W/L. W/L is wins ÷ losses with two decimals; with 0 losses it equals the wins.
  - Shows "no wins yet" if nobody has won. No empty rank lines.
- **Ranking:** wins descending, then W/L descending, then name ascending.
- **On `MatchResult`:**
  - Each winner gets +1 win and each loser +1 loss for that game type. `Draw` is ignored (neither win nor loss).
  - The stored name is replaced by the latest one; the UUID stays the key.
  - A malformed result (duplicate UUID, or the same player as winner and loser) or an unknown game type is rejected entirely and logged.
  - The result is applied one tick after it arrives.
- **Refresh:** only boards of the affected game type, and only if their lines changed. No per-tick work.
- **World lifecycle:**
  - A board whose world is not loaded stays saved and inactive, and is shown again on world load.
  - Chunk unload is handled by the host hologram.
  - A board whose game type is no longer listed keeps its last ranking and is marked in `list`.
- **Stored data:** only player UUID, name, and wins/losses per game type, plus boards (id, world, position, game type).
- **When data is saved:** loaded at init, then saved on clean stop, on the autosave interval when changed, and on board place/remove.
  - Writes are atomic (temporary file, then rename).
  - A corrupt file is moved to `<name>.toml.broken`, an error is logged, and the extension starts empty.
  - A crash loses the changes since the last autosave.

## Commands and permissions
| Command | Permission |
|---|---|
| `/statsboard place <id> <gametype> [<x> <y> <z> [<world>]]` | `statsboard.place` |
| `/statsboard remove <id>` | `statsboard.remove` |
| `/statsboard list` | `statsboard.list` |

- A player may omit the coordinates (their own position and world are used). The console must give `<x> <y> <z> <world>`.
- `place` validates the game type against the orchestrator and refuses duplicate ids.
- Completion is wanted for game types and board ids.

## Configuration and data
- `config.toml`: `autosave_interval_ticks = 1200` (0 rejected). Unknown keys are rejected.
- Data directory: `stats.toml`, `boards.toml`.

## Host capabilities used (old API)
- **Events:** `on_commands`, `on_world_load`, `on_world_unload`, `on_shutdown`.
- **Scheduler:** `enable_scheduler`, `scheduler::run_repeating` (autosave), `scheduler::run_later(1)` (apply results and restore boards on the next tick, because `init` and the world events get no `Server`).
- **Holograms:** `create_hologram(world, position, text, Billboard)`, `set_hologram_text`, `remove_hologram`, using `HologramId`. The host drops holograms with their world.
- **Cross-extension:** `services::get(games)`, action listener for `MatchResult`.
- **Commands:** sender kind (player or console), sender position and world, double/string arguments.
- **Persistence:** `context.config()`, `context.data_directory()`.

## Notes for the API design round (not decisions)
- A pure consumer: it subscribes to a result topic, calls one service, and drives display objects. A good fit for an out-of-process node.
- It needs a **hologram / text-display service** on the server, with handles that survive chunk unload, plus world load/unload events.
- It needs command **suggestions** that can call services (the gap in the old API).
- It shows why events should carry enough context (game type, names) that consumers need no extra round-trips.
