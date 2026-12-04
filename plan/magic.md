# Extension: magic

> Source: `SteelExtensionExperiment/extension-example@pvp-event`, crate `magic/`.
> Written for the previous native extension API (`steel-extension-api`, stabby dylibs). Recorded here as input for the Steel Graph design ([plan.md](plan.md)).

## Purpose
A wand, a spell menu and a mana scoreboard that work on an **unmodified Minecraft client**. An optional server resource pack adds a textured wand and mana meter. Independent of other extensions: it shares the HUD and player data APIs with *creatures*, but has no dependency.

## Dependencies
None.

## Behavior
- **Getting a wand:** `/kit` (or `/magic:kit` when another extension also registers `kit`) gives the wand item `magic:wand`.
- **Casting:** aiming and right-clicking with the wand (at air, a block or an entity) cancels the vanilla interaction and opens a read-only vanilla chest menu. The menu icons never become inventory items. Choosing a spell closes the menu and casts it immediately along the current aim.
- **Mana:** stored as public, domain-scoped player data. Spending is atomic. Mana regenerates over time; a heartbeat runs every 20 ticks.
- **Spells** (default mana cost):

| Spell | Mana | Behavior |
|---|---:|---|
| Fireball | 12 | Native projectile damage and ignition |
| Ice projectile | 10 | Damage plus native Slowness III for 5 s |
| Stone projectile | 8 | Native projectile damage |
| Summon fire | 18 | Ignites nearby targets and places a native fire block in air |
| Earth wall | 22 | Temporary 3×3 dirt wall against the impact face |
| Water spring | 20 | Temporary native water source in air |
| Lightning | 35 | Vanilla bolt visuals with explicit area damage and ignition (no real lightning entity, no mob transformations) |
| Projectile shield | 25 | Reduces damage whose cause is in the `minecraft:is_projectile` tag |
| Physical shield | 30 | Reduces direct melee damage (configured causes/tags) |

- **Projectiles:** native thrown-item movement and collision, with an impact callback that gets the face and the target.
- **Area spells:** query a cube with a two-block radius around the impact and exclude the caster.
- **Temporary terrain:**
  - Refuses occupied positions, block entities and competing temporary claims.
  - The restore deadline survives chunk unload and restart. Any intervening state change cancels the restore, so newer edits are kept.
  - Native fire spread and water flow stay active, as ordinary world simulation.
- **Protection (shields):** lasts `protection_ticks` (15 s by default), measured in persistent domain game time. Incoming damage is multiplied by `protection_multiplier`; 0 cancels it.

## Commands
| Command | Access |
|---|---|
| `/magic:kit` (also `/kit` if unclaimed) | default access |

## Configuration
`extensions/magic-example/config.toml` (restart after editing):
```toml
maximum_mana = 100.0
regeneration = 4.0 # per second
costs = [12.0, 10.0, 8.0, 18.0, 22.0, 20.0, 35.0, 25.0, 30.0]
damage = [6.0, 3.0, 5.0, 2.0, 0.0, 0.0, 8.0]
projectile_speed = 1.4
terrain_ticks = 200
protection_ticks = 300
protection_multiplier = 0.25
physical_causes = ["minecraft:mob_attack", "minecraft:mob_attack_no_aggro", "minecraft:sting"]
physical_tags = ["minecraft:is_player_attack"]
```

## Shared data and HUD
Public player compound paths, in the current domain:

| Path | Meaning |
|---|---|
| `magic:state/mana/current` | Current mana. Spending is atomic |
| `magic:state/mana/maximum` | Capacity, set once and respected on later writes |
| `magic:state/protection/projectile_until` | Domain game-time deadline (NBT long) |
| `magic:state/protection/physical_until` | Domain game-time deadline (NBT long) |

The HUD source `magic-example:default` binds `player_mana` (a gauge alias) and `player_max_mana`. It renders current/maximum mana and a 20-segment meter above the armor bar:
- Clients with the pack get bitmap glyphs; other clients get blue text segments.
- Vanilla action-bar messages temporarily replace the meter.
- The server owner can use `${player_mana}` and `${bar(player_mana, 20)}` in other HUD surfaces.

## Content and assets
- Item `magic:wand`: max stack 1, fallback appearance `minecraft:blaze_rod`, with a custom model.
- Mana HUD sprites.
- Resource pack assets: `assets/magic/items/wand.json`, `models/item/wand.json`, `textures/item/wand.png`, `textures/hud/mana.png`, packaged into Steel's combined server pack.

## Host capabilities used (old API)
- **Content (`on_content`):** `register_item(ItemDefinition { key, name, max_stack_size, appearance })` and HUD sprite registration.
- **Sync events with cancellation and modification:**
  - `subscribe_interact` (Normal): cancel, then open the menu
  - `subscribe_interact_entity` (Normal): cancel, then open the menu
  - `subscribe_damage` (High): read cause and cause-in-tag, then `set_cancelled` or `set_amount`
  - `on_server_tick`, `on_commands`
- **Menus:** `menus::handler(click callback)`, `open_menu_with(player, title, rows, items, handler)`, `close_menu`.
- **World (`with_world`):**
  - Entities: `game_time`, `entities_near(pos, r)`, `hurt_entity`, `ignite_entity`
  - Projectiles: `throw_projectile(ProjectileSpec)` with an `Impact` callback
  - Blocks: `set_temporary_block(pos, expected, placed, ticks)`, `default_block_state`
  - Effects: `spawn_particle`, `strike_lightning_effect`, `play_sound`
- **Players:** `player_data(player)` (NBT-like compound, atomic updates), `held_item`, `give(player, ItemSpec)`, `message`, `players()`.
- **HUD:** `context.hud_source(name)`, `source.bind(alias, data path)`.

## Notes for the API design round (not decisions)
- This is the **most in-tick, synchronous** extension of the set:
  - It cancels interactions and modifies damage amounts while the event is in flight.
  - It handles projectile impacts and menu clicks immediately.
  - None of this can wait for an out-of-process round-trip.
- Content (custom item, HUD sprites, resource-pack assets) needs the **in-process / native track** or a declarative content definition.
- Parts that could be declarative rules: "item X right-click → cancel and emit an event", and "damage multiplier while a player-data deadline is in the future".
- Player data with atomic updates and public paths is a **shared state** capability. In ROS2 terms it could be server-owned parameters or a key/value service, but atomic spending must happen server-side.
