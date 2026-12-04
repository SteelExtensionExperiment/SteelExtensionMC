# Extension: world-cloner

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crates `world-cloner/` and `world-cloner-api/`, spec `world-cloner/specs/001-world-cloner/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
Loads saved Steel worlds ("templates") into RAM once at startup and stamps out any number of RAM-only copies as runtime worlds, for minigame servers. Consumed by [arena-manager](arena-manager.md). The service plus `/worldcloner` admin commands make it usable without another extension.

Status (per its README): wired to host spec `005-world-templates`. The unit tests run against a small `HostWorlds` interface. No live-server run yet.

## Dependencies
None. It is consumable by others through `depends` or `soft_depends`. It needs host spec 005 (world templates); on a host without those bindings it fails to load instead of half-working.

## Behavior
- **Templates:** standalone Steel-saved world folders that the running server does not use, declared in the configuration.
  - On the first server tick, every template starts loading into RAM in the background, without blocking the tick. Each result is logged once.
  - A template that fails is marked Failed and does not stop the others or the server.
  - Template folders are never modified.
- **States:** the host registry is the source of truth (`Loading`, `Ready`, `Failed` plus a message). The extension holds no template data.
- **Clone:** maps a bare template name to its host key and creates world `domain:world` in a new or existing domain.
  - Settings default to the template's own. The game mode defaults to the configured `default_game_mode`, and the caller can override it.
  - Unknown, Loading or Failed templates fail immediately with a clear message (`unknown template <name>`, `template is still loading`).
- **Create:** a generated world from a registered generator key, with complete `WorldSettings`.
- **Remove:** retires a runtime world. The host refuses worlds from `worlds.toml`.
- **Operations:** every clone, create or remove returns an `Operation` that the caller polls on later ticks until `Ready` or `Failed`. Never sleep or spin. The first read after completion consumes the result. Unread results stay in the host table for the life of the process.
- **Commands:** commands that start operations report the final result to the sender and to the log.

## Commands and permissions
| Command | Permission |
|---|---|
| `/worldcloner templates` | `worldcloner.templates` |
| `/worldcloner clone <template> <key> <new\|existing>` | `worldcloner.clone` |
| `/worldcloner create <generator> <key> <new\|existing>` | `worldcloner.create` |
| `/worldcloner remove <key>` | `worldcloner.remove` |

`<key>` is `domain:world`. Template names should be suggested on completion.

## Configuration
`extensions/world-cloner/config.toml`:
```toml
[[templates]]
name = "skywars_a"               # unique; letters, digits, '_' and '-'
path = "templates/skywars_a"     # relative to the data directory; must not escape it
default_game_mode = "survival"   # survival | creative | adventure | spectator

[create]                         # optional; only for `/worldcloner create`
seed = 0
spawn = [0, 64, 0]
default_game_mode = "survival"
difficulty = "normal"            # peaceful | easy | normal | hard
```
An invalid entry (a duplicate, bad characters, an absolute or escaping path, an unknown game mode) stops the extension, and the message names the entry.

## Contract it provides (`world-cloner-api`)
Service `world-cloner:clone/v1` (`WorldCloner`):
- `templates() -> [TemplateInfo { name, state, message }]`
- `clone_world(CloneRequest { template, key, target: CloneTarget, settings: CloneSettings }) -> Result<Operation>`
- `create_world(CreateRequest { key, generator, target, settings: WorldSettings }) -> Result<Operation>`
- `remove_world(key) -> Result<Operation>`

`TemplateState`, `TemplateStatus`, `CloneTarget` and `CloneSettings` are host types (spec 005), re-exported.

## Host capabilities used (old API)
- **Events:** `on_commands`, `register_server_tick` (starts template loading on the first tick and tracks command operations).
- **World templates:** `load_template(key, path)`, `template_status(key)`, `clone_world`, `create_world` (generator + settings), `remove_world`, all returning `Operation`.
- **Operations:** `operation_status(Operation)` → `OperationState`.
- **Other:** `services::register::<DynWorldCloner>`, `message(player, text)`, `context.config()`, `context.data_directory()`.

## Notes for the API design round (not decisions)
- Most of the heavy lifting is **host functionality** (spec 005: RAM templates and clones). Steel needs these as server capabilities whatever the extension model is.
- The extension itself is thin: config validation, name mapping and a service facade. It fits an out-of-process node, or could even become a built-in server service.
- Clone, create and remove are long-running, so they map to ROS2 **actions** (goal → feedback → result) or to a service returning an operation id plus a status topic.
