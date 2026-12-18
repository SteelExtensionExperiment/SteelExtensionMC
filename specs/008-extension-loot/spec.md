# Feature Specification: Extension Loot Tables (host platform)

**Feature Branch**: `008-extension-loot`

**Created**: 2026-12-14

**Status**: Approved 2026-12-14 (D1-D11 and the proposals for O1-O4)

**Input**: Hunger games plan B2/B3 (`extension-example/hunger-games/specs/001-hunger-games/plan.md`):
"All loot tables should be possible to be extended and new ones should be possible to be registered."
Extensions must (1) register new loot tables, (2) add to any existing table, vanilla or extension, and
(3) read and set the pending loot table of a chest, so a map can be prepared once and used as a template.
For chests the supported features should cover as much as possible.

Vanilla target: `0.17.2+mc26.3`. The repo's `minecraft-src/` is not generated, so vanilla was read from
`/home/jonas/minecraft/minecraft_26.3/net/minecraft/`. Evidence: [research.md](research.md).
API: [contracts/host-api.md](contracts/host-api.md).

## Decisions (approved 2026-12-14)

| # | Proposal |
| --- | --- |
| D1 | **Registration happens in the existing pre-init content phase.** `ContentRegistry` (`Hooks::on_content`) gets `register_loot_table` and `add_loot_pools`. The loot registries stop being `LazyLock`s filled with vanilla only (`table_registry.rs:12`, `behavior_registry.rs:66`); they are built in `bootstrap::init_globals` like the block behavior registry: vanilla first, then registration hooks in extension order, then freeze. Changes need a restart. |
| D2 | **Extension tables are typed, ABI-stable data, evaluated by the host.** A `cdylib` cannot pass a Rust `fn(&mut LootContext, ..)` (R2). `LootTableSpec` is a `#[stabby::stabby]` mirror of Steel's own loot model (`steel-core/build/loot_tables/model.rs`): table → pools → entries → modifiers / conditions, number providers. No JSON crosses the ABI and nothing is parsed at runtime (AGENTS.md "Registries"). |
| D3 | **Phase 1 scope = every kind vanilla chest tables use** (R4, counted over all 58 `loot_table/chests/**` files): entries `item`, `empty`, `loot_table`; numbers `constant` (a plain number) and `uniform`; modifiers `set_count`, `set_damage`, `enchant_randomly`, `enchant_with_levels`, `set_enchantments`, `set_potion`, `set_stew_effect`, `set_instrument`, `set_name`, `set_ominous_bottle_amplifier`, `exploration_map`, `filtered` (item filter: component predicate `map_id`), `discard`; conditions `random_chance`, `inverted`, `location_check` (location predicate: `biomes`). Static item components (name, lore, enchantments, unbreakable) come from the entry's `ItemSpec`. Every other kind Steel compiles is phase 2 (O1), added as new enum variants without breaking the layout. |
| D4 | **One implementation per kind.** Today much of each kind's logic is emitted inline into `steel-core/src/loot/generated/tables.rs` by `steel-core/build/loot_tables/` (R3). For every D3 kind the logic moves into a runtime function in `steel-core/src/loot/` (next to `modifiers.rs`, `predicates.rs`, `enchanting.rs`); the generated code calls it and so does the extension evaluator. Vanilla and extension tables cannot drift, and vanilla output stays unchanged (SC-001). |
| D5 | **The table registry stores what a key runs.** `LootTableBehaviorRegistry` keeps compiled `fn` pointers for vanilla and gains a `Spec` variant holding the validated, converted extension table (`Arc`). `LootTable::emit_raw` / `emit_raw_async` dispatch on it. Extension tables get a `'static LootTable` identity in `LOOT_TABLES` like vanilla ones (registered before freeze). |
| D6 | **The evaluator follows vanilla's algorithms** (R5): `LootPool.addRandomItems` (rolls + `floor(bonus_rolls × luck)`, pool condition, pool modifier), weighted pick with `max(floor(weight + quality × luck), 0)`, entry conditions and modifiers, `NestedLootTable` running the referenced table with the same context and random, table-level modifier. It provides the resumable path always and the direct path when no kind in the table needs chunk I/O; otherwise the direct path returns `RequiresResumption`, as compiled resumable-only tables do (`table.rs:87-92`). |
| D7 | **`add_loot_pools(table, pools)` appends pools to any registered table**, vanilla or extension, in extension registration order. They run after the table's own pools, with the same context and random, and their output passes through the table's table-level modifier like the table's own pools (as NeoForge's `LootTableLoadEvent` adds pools into the table). Vanilla chest tables have no table-level modifier today (R4), so this only matters for other tables. |
| D8 | **Validation at registration, failing startup.** Unknown item, enchantment, potion, structure tag, biome, instrument or referenced table; weight `< 0`; `min > max`; `set_count` above 64 (hunger games O10); a modifier or condition whose context parameters the table's `param_set` does not provide (vanilla `ValidationContext`); reference cycles across tables, including appended pools; a key already registered; `add_loot_pools` on an unknown key. The error names the extension, the table and the path inside the spec. The runtime cycle guard (`context.visited`) stays. |
| D9 | **`random_sequence` is optional and copied as given.** `None` (the default) means seed 0 uses the world's live loot random, which every world seeds from `rand::random()` (`world/mod.rs:488`). A table that names a sequence behaves like vanilla tables with one. |
| D10 | **Container bindings on `World<'_>`**: `container_loot(pos)` returns the pending table and seed; `set_container_loot(pos, Option<ContainerLoot>)` sets or clears it through `RandomizableContainer::set_loot_table` and marks the block entity changed so it is saved. Loaded chunks only, like `World::block` (`bindings.rs:210`). Errors: no block entity, not a randomizable container, unknown table. The table is checked here because an unknown key otherwise produces an empty chest without an error (`operation.rs:188`). |
| D11 | **Namespaces.** An extension may register tables only in its own namespace (the key namespace equals its extension id) and may append pools to any table. `minecraft:` is reserved for vanilla. |

## User Scenarios & Testing *(mandatory)*

The "user" is an extension author calling the bindings in [contracts/host-api.md](contracts/host-api.md).

### User Story 1 - Register a new chest table (Priority: P1)

The hunger-games extension registers `hungergames:normal` with weighted items, counts, random enchantments
and damage, and a chooser table `hungergames:random` whose entries reference four other tables.

**Independent Test**: register the tables, set `hungergames:random` on a chest, open it in two fresh worlds,
compare.

**Acceptance Scenarios**:

1. **Given** a registered table, **When** a chest with it (seed 0) is opened, **Then** it fills like a
   vanilla chest (random slots, stacks split as `LootTable.fill` does).
2. **Given** the same chest in two fresh clones, **When** opened, **Then** the contents differ (seed 0,
   no `random_sequence`), within normal probability.
3. **Given** a fixed nonzero seed, **When** opened twice in fresh worlds, **Then** the contents are equal.

### User Story 2 - Extend an existing table (Priority: P1)

An extension appends a pool with a golden apple to `minecraft:chests/simple_dungeon`.

**Acceptance Scenarios**:

1. **Given** the appended pool, **When** the table rolls, **Then** the vanilla pools produce exactly what
   they produce without the extension for the same random state, followed by the appended pool's items.
2. **Given** two extensions appending to the same table, **Then** pools run in extension registration order.

### User Story 3 - Prepare a map's chests (Priority: P1)

During setup the hunger-games extension sets and reads a chest's pending loot table; the world is saved and
used as a template.

**Acceptance Scenarios**:

1. **Given** a chest, **When** `set_container_loot(pos, Some({table, 0}))` runs and the world is saved and
   loaded again, **Then** `container_loot(pos)` returns the same table and seed.
2. **Given** `None`, **Then** the pending table is cleared.
3. **Given** an unknown table, a non-container block, or an unloaded chunk, **Then** an error and no change.

### User Story 4 - A bad table never starts (Priority: P2)

1. **Given** a spec with an unknown item, a cycle, `set_count` above 64, or `exploration_map` in a table whose
   `param_set` has no origin, **When** the server starts, **Then** startup fails with the extension, table
   and path named.

### Edge Cases

- A `loot_table` entry referencing a table appended to later: allowed; appended pools are part of what the
  key runs.
- An extension table referencing a vanilla table with a `random_sequence`: the nested table uses the outer
  context's random (vanilla `NestedLootTable`), so wrapping makes vanilla tables random per clone.
- Direct (non-resumable) callers such as block drops calling an extension table that contains
  `exploration_map`: `RequiresResumption`, as for compiled tables.
- Luck: only `bonus_rolls` and `quality` use it, as vanilla.
- A chest opened while its loot is being generated: existing `RandomizableContainer` behavior, unchanged.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: `ContentRegistry::register_loot_table(spec)` MUST register a new table during pre-init (D1, D11).
- **FR-002**: `ContentRegistry::add_loot_pools(key, pools)` MUST append pools to any registered table (D7).
- **FR-003**: After pre-init, both loot registries MUST be frozen; later calls fail.
- **FR-004**: The evaluator MUST support exactly the phase 1 kinds (D3) with vanilla semantics (D6).
- **FR-005**: Each phase 1 kind MUST have one runtime implementation shared with the generated code (D4).
- **FR-006**: Vanilla tables MUST produce identical output before and after the change for the same seed (SC-001).
- **FR-007**: Registration MUST validate as in D8 and fail startup on error.
- **FR-008**: `World::container_loot` / `set_container_loot` MUST behave as D10.
- **FR-009**: All new API types MUST be `#[stabby::stabby]` with ABI-stable fields only; recursive kinds use
  `stabby::boxed::Box` (as `menus.rs` does for its boxed values).
- **FR-010**: Existing bindings, events and loot behavior MUST keep their layout and behavior.
- **FR-011**: No hook action or extension callback runs while loot or container locks are held
  (`specs/extension-communication.md`).

### Key Entities

- **LootTableSpec** `{ key, param_set, random_sequence?, pools, modifiers }`.
- **LootPoolSpec** `{ rolls, bonus_rolls, entries, conditions, modifiers }`.
- **LootEntrySpec** `{ kind: Item(ItemSpec) | Empty | Table(key), weight, quality, conditions, modifiers }`.
- **NumberSpec**, **LootModifierSpec**, **LootConditionSpec**: enums of the D3 kinds.
- **ContainerLoot** `{ table, seed }`.

## Success Criteria *(mandatory)*

- **SC-001**: Every vanilla loot table (not only chests) gives byte-identical items before and after D4 for a
  fixed set of seeds and contexts (golden test over the existing generated tables).
- **SC-002**: Each of the 58 vanilla chest tables, rebuilt as a `LootTableSpec` in a test, gives the same items
  as its compiled version for the same seeds. This proves phase 1 covers chests completely.
- **SC-003**: Every D8 error case fails registration with a message naming table and path.
- **SC-004**: Startup time grows by less than 50 ms with 100 registered extension tables (proposal).

## Assumptions

- **A1**: Extensions build `LootTableSpec` values themselves (hunger games from its own `loot.toml`); the
  host has no file format for loot.
- **A2**: `ItemSpec` (`steel-extension-api/src/items.rs`) is enough for static item data; lossless item
  components (spec 007) are not needed for phase 1.
- **A3**: Out of scope: `/reload` for loot tables (`server/resources/mod.rs:31` TODO), replacing a whole
  table, removing pools, loot modifier callbacks (O3), block, entity and fishing kinds (O1).

## Decided items

- **O1 (decided)**: phase 2 = every remaining kind Steel compiles (8 entries, 27 modifiers, 18 conditions in
  total, R3) so block, entity and archaeology tables can be written too. Decided: later spec; phase 1 covers
  all chest tables (SC-002).
- **O2 (decided)**: may an extension replace a whole vanilla table (NeoForge `LootTableLoadEvent::setTable`)?
  Decided: no for now; appending covers the request.
- **O3 (decided)**: a NeoForge-style global loot modifier (callback that edits the generated items of any
  table at roll time). Calling extension code during loot generation needs its own design (async jobs, locks).
  Decided: separate later spec.
- **O4 (decided)**: D11 restricts new keys to the extension's own namespace. Decided: yes.
