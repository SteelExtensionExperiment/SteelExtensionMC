# Research: Extension Loot Tables

Checked on 2026-12-14 against branch `pvp-event` (`20add53c`, master merged) and vanilla
`/home/jonas/minecraft/minecraft_26.3/net/minecraft/` (target `+mc26.3`, `Cargo.toml:33`).

## R1. What already works

- Every vanilla loot table is compiled at build time: `steel-core/build/loot_tables/` reads
  `steel-utils/build_assets/builtin_datapacks/minecraft/loot_table/**` (`build.rs:27` `DATAPACK_ROOT`) and
  emits `steel-core/src/loot/generated/tables.rs` (6.7 MB). Includes enchanting (#1003) and exploration maps
  (#886, `crate::maps::MapItemSavedData`).
- Chests fill lazily on open (`RandomizableContainer::unpack_loot_table`,
  `steel-core/src/block_entity/randomizable_container.rs`); the pending table is saved and loaded
  (`steel-core/src/server/tests/loot_saves.rs`).
- Loot generation is resumable (`LootTableAsyncFunction`) because some kinds need chunk I/O.

## R2. Why extensions cannot register tables today

- `LOOT_TABLES` (`steel-core/src/loot/table_registry.rs:12`) is a `LazyLock` that registers vanilla tables and
  freezes on first access. TODO at line 11: "Allow loot table customization before freezing, through the same
  initialization flow as the other registries".
- `VANILLA_TABLES` (`behavior_registry.rs:66`) maps keys to `LootTableFunction` / `LootTableAsyncFunction`,
  plain Rust `fn` pointers taking `&mut LootContext`. They cannot carry data and cannot cross the `cdylib`
  ABI (extensions are `crate-type = ["cdylib", "rlib"]`).
- `LootTable::emit_raw` / `emit_raw_async` (`table.rs:40-92`) look a key up there; unknown → `MissingTable`,
  resumable-only → `RequiresResumption`.
- `LootTable` (`table.rs:13`) is only identity: `key`, `param_set`, `random_sequence`.
- The extension API has no loot registration and no container loot binding (`steel-extension-api/src/`:
  only `drop_loot` on break events, and `config.loot_table = None` for custom blocks).

## R3. Kinds Steel compiles, and where their logic lives

From the build emitters' serde names (`steel-core/build/loot_tables/{entries,modifiers,conditions}/`,
`numbers.rs`):

- entries (8): `item`, `tag`, `loot_table`, `dynamic`, `empty`, `alternatives`, `group`, `sequence`;
- numbers (4): `constant`, `uniform`, `binomial`, `linear`;
- modifiers (27, including the helper names): `apply_bonus`, `copy_components`, `copy_state`, `discard`,
  `enchant_randomly`, `enchant_with_levels`, `enchanted_count_increase`, `exploration_map`,
  `explosion_decay`, `filtered`, `furnace_smelt`, `limit_count`, `sequence`, `set_components`, `set_count`,
  `set_damage`, `set_enchantments`, `set_instrument`, `set_name`, `set_ominous_bottle_amplifier`,
  `set_potion`, `set_stew_effect`, plus bonus formulas;
- conditions (18): `all_of`, `any_of`, `inverted`, `random_chance`, `random_chance_with_enchanted_bonus`,
  `location_check`, `match_tool`, `match_block`, `table_bonus`, `survives_explosion`, `killed_by_player`,
  `entity_properties`, `damage_source_properties`, and entity-target variants.

Vanilla 26.3 also has `SlotLoot` (`entries/SlotLoot.java`), which the build does not support; not needed here.

The emitters (3,264 lines) mix calls into runtime helpers (`loot/modifiers.rs`: `set_enchantment`,
`set_potion`, `set_damage`, `smelt`, `uniform_bonus`; `loot/predicates.rs`; `loot/enchanting.rs`) with logic
emitted inline. Example: `exploration_map` emits the structure-tag lookup, search and map creation inline
(`modifiers/exploration_map.rs:40-49`). D4 moves inline logic into runtime functions.

## R4. What vanilla chest tables use

Counted over the 58 files in `loot_table/chests/**`:

- every table: `"type": "minecraft:chest"` (param set) and a `random_sequence`;
- entries: `item` 776, `empty` 35, `loot_table` 8;
- numbers: `uniform` only (plain numbers are constants);
- modifiers: `set_count` 491, `enchant_randomly` 50, `enchant_with_levels` 31, `set_damage` 24,
  `exploration_map` 18, `filtered` 18 (item filter `predicates: { minecraft:map_id: {} }`, `on_fail: discard`),
  `set_potion` 12, `set_name` 8, `set_stew_effect` 2, `set_ominous_bottle_amplifier` 2,
  `set_instrument` 1, `set_enchantments` 1;
- conditions: `inverted` 8 (each around `location_check`), `location_check` 9 (location predicate `biomes`),
  `random_chance` 2;
- shape: pool `condition` 2, pool `modifier` 2, entry `condition` 9; no table-level modifier.

## R5. Vanilla algorithms to mirror

- `LootPool.addRandomItems` (`storage/loot/LootPool.java`): pool condition, decorate with pool modifier,
  `count = rolls.getInt + Mth.floor(bonusRolls.getFloat × luck)`, then `addRandomItem` count times.
- Weight with luck: `LootPoolEntryContainer.getWeight(luck)` → entry `getWeight`, built from `weight` and
  `quality` (`entries/LootItem.java:24-28`).
- `NestedLootTable` (`entries/NestedLootTable.java:46,59`): `table.getRandomItemsRaw(context, output)`, same
  context and random.
- `LootTable.fill` (`LootTable.java:146-204`): available slots shuffled, items split; Steel already ports
  this for all tables.
- Seed: `LootContext.Builder.withOptionalRandomSeed` (`LootContext.java:122`): nonzero seed → own random;
  otherwise `create(randomSequenceKey)` (`:139-142`) uses the server's named sequence, else
  `level.getRandom()`.

## R6. Random sources in Steel

- `World::request_loot_random` / `with_loot_random` (`loot/world_random.rs:104-142`): nonzero seed → legacy
  random from the seed; else the table's named sequence from the domain's `RandomSequences`; else the world's
  `loot_random`.
- `loot_random` is seeded with `rand::random()` per world (`world/mod.rs:488`).
- Temporary worlds get fresh `RandomSequences::new(request.seed)` per new temporary domain
  (`server/temporary/mod.rs:94`). Vanilla keeps one server-wide sequence. So a vanilla table with a
  `random_sequence`, assigned with seed 0 in a template, can repeat between clones; an extension table
  without one does not.

## R7. Registration pattern to follow

- `client_content::on_registration` (`steel-registry/src/client_content/registration.rs:28`) and
  `BlockBehaviorRegistry::on_registration` / `on_content_registration` (`behavior/block/registry.rs:94-120`)
  collect hooks in a `SyncMutex<Option<Vec<..>>>`, run them once in `run_registration_hooks`, then refuse
  later calls.
- `bootstrap::init_globals` (`steel-core/src/bootstrap.rs`) runs `init_vanilla_registry`, then
  `init_behaviors`, `init_block_entities`, `init_entities`. Loot registries join here (D1).
- Extension side: `Hooks::on_content` (`steel-extension-api/src/content/registration.rs:18`) runs a callback
  with `ContentRegistry` before freeze; errors fail the extension's registration.

## R8. Container side

- `BlockEntity::as_randomizable_container()` (`block_entity/mod.rs:559`). `RandomizableContainer` is
  implemented by `ChestBlockEntity` (`entities/chest/mod.rs:211`) and `BarrelBlockEntity`
  (`entities/barrel.rs:206`). Whether a trapped chest gets a randomizable block entity is not verified
  (no `trapped_chest` reference in `steel-core/src` outside a chunk test); the binding returns "not a
  randomizable container" if not.
- `RandomizableContainerStorage::set_loot_table` (`randomizable_container/storage.rs:207`) replaces the
  pending loot and bumps a generation counter; it does not call `set_changed`, so the binding must
  (`block_entity/mod.rs:298`).
- Existing world bindings refuse unloaded chunks: `World::block` "Reads a loaded block. Unavailable chunks
  and out-of-bounds positions are errors." (`steel-extension-api/src/bindings.rs:210`).
- `SeededContainerLoot { loot_table: Identifier, seed: i64 }`
  (`steel-registry/src/data_components/components/container_loot.rs:18`).
