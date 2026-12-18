//! Converts extension loot specs into host loot tables and serves container loot.

use std::{slice, sync::Arc};

use stabby::{
    boxed::Box as ApiBox, option::Option as ApiOption, string::String as ApiString,
    vec::Vec as ApiVec,
};

use steel_core::block_entity::{BlockEntity, RandomizableContainer};
use steel_core::inventory::lock::ContainerLockGuard;
use steel_core::loot::spec::{
    FloatProvider, IntProvider, ItemFilter as CoreItemFilter, LootConditionSpec as Condition,
    LootEntryKind as CoreEntryKind, LootEntrySpec as CoreEntry, LootFunctionSpec as Function,
    LootModifierSpec as CoreModifier, LootPoolSpec as CorePool, LootRegistrationBatch,
    LootTableSpec as CoreTable, RegistrySet,
};
use steel_core::loot::{LOOT_TABLES, NameTarget as CoreNameTarget};
use steel_core::world::World as SteelWorld;
use steel_registry::{
    Registry, RegistryExt, TaggedRegistryExt,
    data_components::vanilla_components::SeededContainerLoot, enchantment::Enchantment,
};
use steel_utils::Identifier;

use super::{
    content::ContentRegistration, events::parse_text, items::to_stack, position, read_block,
};
use crate::{
    BlockPos,
    loot::{
        ContainerLoot, ItemFilter, KeySet, LootConditionSpec, LootEntryKind, LootEntrySpec,
        LootModifierSpec, LootPoolSpec, LootTableSpec, NameTarget, NumberSpec,
    },
};

/// Tables and pools one extension registers during its content phase.
pub(crate) struct LootBatch(LootRegistrationBatch);

impl LootBatch {
    pub(crate) fn new(namespace: &str) -> Self {
        Self(LootRegistrationBatch {
            namespace: namespace.to_owned(),
            tables: Vec::new(),
            appended: Vec::new(),
        })
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.0.tables.is_empty() && self.0.appended.is_empty()
    }

    pub(crate) fn into_inner(self) -> LootRegistrationBatch {
        self.0
    }
}

pub(crate) fn register_table(
    registration: &mut ContentRegistration<'_>,
    spec: LootTableSpec,
) -> Result<(), String> {
    let key = parse_key(spec.key.as_str())?;
    let path = format!("loot table {key}");
    let registry = &*registration.registry;
    let batch = &mut registration.loot.0;
    if key.namespace != batch.namespace {
        return Err(format!(
            "{path}: key must use namespace {}",
            batch.namespace
        ));
    }
    if batch.tables.iter().any(|table| table.key == key) {
        return Err(format!("{path}: key is already registered"));
    }
    let table = CoreTable {
        param_set: parse_key(spec.param_set.as_str())
            .map_err(|error| format!("{path}.param_set: {error}"))?,
        random_sequence: Option::from(spec.random_sequence)
            .map(|sequence: ApiString| parse_key(sequence.as_str()))
            .transpose()
            .map_err(|error| format!("{path}.random_sequence: {error}"))?,
        pools: pools(registry, &spec.pools, &path)?,
        modifiers: modifiers(registry, &spec.modifiers, &format!("{path}.modifiers"))?,
        key,
    };
    batch.tables.push(table);
    Ok(())
}

pub(crate) fn add_pools(
    registration: &mut ContentRegistration<'_>,
    table: &str,
    specs: ApiVec<LootPoolSpec>,
) -> Result<(), String> {
    let key = parse_key(table)?;
    let pools = pools(
        registration.registry,
        &specs,
        &format!("pools added to {key}"),
    )?;
    registration.loot.0.appended.push((key, pools));
    Ok(())
}

fn parse_key(key: &str) -> Result<Identifier, String> {
    key.parse()
        .map_err(|error: &str| format!("invalid key {key:?}: {error}"))
}

fn whole(value: f32, path: &str) -> Result<i32, String> {
    if value.fract() != 0.0 || !value.is_finite() {
        return Err(format!("{path}: {value} is not a whole number"));
    }
    Ok(value as i32)
}

fn int(number: NumberSpec, path: &str) -> Result<IntProvider, String> {
    Ok(match number {
        NumberSpec::Constant(value) => IntProvider::Constant(whole(value, path)?),
        NumberSpec::Uniform { min, max } => IntProvider::Uniform {
            min: whole(min, path)?,
            max: whole(max, path)?,
        },
    })
}

const fn float(number: NumberSpec) -> FloatProvider {
    match number {
        NumberSpec::Constant(value) => FloatProvider::Constant(value),
        NumberSpec::Uniform { min, max } => FloatProvider::Uniform { min, max },
    }
}

/// Resolves a holder set against a tagged registry.
fn key_set<T: 'static>(
    set: &KeySet,
    kind: &str,
    has_tag: impl Fn(&Identifier) -> bool,
    by_key: impl Fn(&Identifier) -> Option<&'static T>,
    path: &str,
) -> Result<RegistrySet<T>, String> {
    match set {
        KeySet::Tag(tag) => {
            let tag = parse_key(tag.as_str())?;
            if !has_tag(&tag) {
                return Err(format!("{path}: unknown {kind} tag {tag}"));
            }
            Ok(RegistrySet::Tag(tag))
        }
        KeySet::Keys(keys) => keys
            .iter()
            .map(|key| {
                let key = parse_key(key.as_str())?;
                by_key(&key).ok_or_else(|| format!("{path}: unknown {kind} {key}"))
            })
            .collect::<Result<_, _>>()
            .map(RegistrySet::Entries),
    }
}

fn pools(registry: &Registry, specs: &[LootPoolSpec], path: &str) -> Result<Vec<CorePool>, String> {
    specs
        .iter()
        .enumerate()
        .map(|(index, pool)| {
            let path = format!("{path}.pools[{index}]");
            Ok(CorePool {
                rolls: int(pool.rolls, &format!("{path}.rolls"))?,
                bonus_rolls: float(pool.bonus_rolls),
                entries: pool
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        self::entry(registry, entry, &format!("{path}.entries[{index}]"))
                    })
                    .collect::<Result<_, String>>()?,
                conditions: conditions(registry, &pool.conditions, &format!("{path}.conditions"))?,
                modifiers: modifiers(registry, &pool.modifiers, &format!("{path}.modifiers"))?,
            })
        })
        .collect()
}

fn entry(registry: &Registry, entry: &LootEntrySpec, path: &str) -> Result<CoreEntry, String> {
    let kind = match &entry.kind {
        LootEntryKind::Item(item) => {
            let mut stack = to_stack(registry, item).map_err(|error| format!("{path}: {error}"))?;
            if stack.is_empty() {
                return Err(format!("{path}: item entries need a non-empty item"));
            }
            stack.set_count(1);
            CoreEntryKind::Item(stack)
        }
        LootEntryKind::Empty => CoreEntryKind::Empty,
        LootEntryKind::Table(key) => CoreEntryKind::Table(parse_key(key.as_str())?),
    };
    Ok(CoreEntry {
        kind,
        weight: entry.weight,
        quality: entry.quality,
        conditions: conditions(registry, &entry.conditions, &format!("{path}.conditions"))?,
        modifiers: modifiers(registry, &entry.modifiers, &format!("{path}.modifiers"))?,
    })
}

fn conditions(
    registry: &Registry,
    specs: &[LootConditionSpec],
    path: &str,
) -> Result<Vec<Condition>, String> {
    specs
        .iter()
        .enumerate()
        .map(|(index, condition)| self::condition(registry, condition, &format!("{path}[{index}]")))
        .collect()
}

fn condition(
    registry: &Registry,
    spec: &LootConditionSpec,
    path: &str,
) -> Result<Condition, String> {
    Ok(match spec {
        LootConditionSpec::RandomChance { chance } => Condition::RandomChance(float(*chance)),
        LootConditionSpec::Inverted(term) => Condition::Inverted(Box::new(condition(
            registry,
            term,
            &format!("{path}.term"),
        )?)),
        LootConditionSpec::LocationCheck {
            biomes,
            offset_x,
            offset_y,
            offset_z,
        } => Condition::LocationCheck {
            biomes: Some(key_set(
                biomes,
                "biome",
                |tag| registry.biomes.get_tag(tag).is_some(),
                |key| registry.biomes.by_key(key),
                path,
            )?),
            offset: [*offset_x, *offset_y, *offset_z],
        },
    })
}

fn modifiers(
    registry: &Registry,
    specs: &[LootModifierSpec],
    path: &str,
) -> Result<Vec<CoreModifier>, String> {
    specs
        .iter()
        .enumerate()
        .map(|(index, modifier)| {
            Ok(CoreModifier {
                function: function(registry, modifier, &format!("{path}[{index}]"))?,
                conditions: Vec::new(),
            })
        })
        .collect()
}

fn enchantments(
    registry: &Registry,
    set: &KeySet,
    path: &str,
) -> Result<RegistrySet<Enchantment>, String> {
    key_set(
        set,
        "enchantment",
        |tag| registry.enchantments.get_tag(tag).is_some(),
        |key| registry.enchantments.by_key(key),
        path,
    )
}

fn optional_modifier(
    registry: &Registry,
    modifier: &ApiOption<ApiBox<LootModifierSpec>>,
    path: &str,
) -> Result<Vec<CoreModifier>, String> {
    match modifier.as_ref() {
        Some(modifier) => modifiers(registry, slice::from_ref(&**modifier), path),
        None => Ok(Vec::new()),
    }
}

#[expect(clippy::too_many_lines, reason = "one arm per modifier kind")]
fn function(registry: &Registry, spec: &LootModifierSpec, path: &str) -> Result<Function, String> {
    Ok(match spec {
        LootModifierSpec::SetCount { count, add } => Function::SetCount {
            count: int(*count, path)?,
            add: *add,
        },
        LootModifierSpec::SetDamage { damage, add } => Function::SetDamage {
            damage: float(*damage),
            add: *add,
        },
        LootModifierSpec::EnchantRandomly {
            options,
            only_compatible,
            include_additional_cost_component,
        } => Function::EnchantRandomly {
            options: options
                .as_ref()
                .map(|options| enchantments(registry, options, path))
                .transpose()?,
            only_compatible: *only_compatible,
            include_additional_cost_component: *include_additional_cost_component,
        },
        LootModifierSpec::EnchantWithLevels {
            levels,
            options,
            include_additional_cost_component,
        } => Function::EnchantWithLevels {
            levels: int(*levels, path)?,
            options: options
                .as_ref()
                .map(|options| enchantments(registry, options, path))
                .transpose()?,
            include_additional_cost_component: *include_additional_cost_component,
        },
        LootModifierSpec::SetEnchantments { enchantments, add } => Function::SetEnchantments {
            enchantments: enchantments
                .iter()
                .map(|amount| {
                    let key = parse_key(amount.enchantment.as_str())?;
                    let enchantment = registry
                        .enchantments
                        .by_key(&key)
                        .ok_or_else(|| format!("{path}: unknown enchantment {key}"))?;
                    Ok((enchantment, int(amount.levels, path)?))
                })
                .collect::<Result<_, String>>()?,
            add: *add,
        },
        LootModifierSpec::SetPotion { potion } => {
            let key = parse_key(potion.as_str())?;
            Function::SetPotion(
                registry
                    .potions
                    .by_key(&key)
                    .ok_or_else(|| format!("{path}: unknown potion {key}"))?,
            )
        }
        LootModifierSpec::SetStewEffect { effects } => {
            for effect in &**effects {
                let key = parse_key(effect.effect.as_str())?;
                if registry.mob_effects.by_key(&key).is_none() {
                    return Err(format!("{path}: unknown mob effect {key}"));
                }
                int(effect.duration, path)?;
            }
            Function::SetStewEffect
        }
        LootModifierSpec::SetInstrument { options } => Function::SetInstrument(key_set(
            options,
            "instrument",
            |tag| registry.instruments.get_tag(tag).is_some(),
            |key| registry.instruments.by_key(key),
            path,
        )?),
        LootModifierSpec::SetName { name, target } => Function::SetName {
            name: name.as_ref().map(|name| parse_text(name.as_str())),
            target: match target {
                NameTarget::CustomName => CoreNameTarget::CustomName,
                NameTarget::ItemName => CoreNameTarget::ItemName,
            },
        },
        LootModifierSpec::SetOminousBottleAmplifier { amplifier } => {
            Function::SetOminousBottleAmplifier(int(*amplifier, path)?)
        }
        LootModifierSpec::ExplorationMap {
            destination,
            decoration,
            zoom,
            search_radius,
            skip_existing_chunks,
        } => {
            let destination = parse_key(destination.as_str())?;
            if registry.structures.get_tag(&destination).is_none() {
                return Err(format!("{path}: unknown structure tag {destination}"));
            }
            let decoration = parse_key(decoration.as_str())?;
            Function::ExplorationMap {
                destination: RegistrySet::Tag(destination),
                decoration: registry
                    .map_decoration_types
                    .by_key(&decoration)
                    .ok_or_else(|| format!("{path}: unknown map decoration {decoration}"))?,
                zoom: i8::try_from(*zoom)
                    .map_err(|_| format!("{path}: zoom {zoom} is too large"))?,
                search_radius: *search_radius,
                skip_existing_chunks: *skip_existing_chunks,
            }
        }
        LootModifierSpec::Filtered {
            item_filter,
            on_pass,
            on_fail,
        } => Function::Filtered {
            item_filter: match item_filter {
                ItemFilter::HasMapId => CoreItemFilter::HasMapId,
            },
            on_pass: optional_modifier(registry, on_pass, &format!("{path}.on_pass"))?,
            on_fail: optional_modifier(registry, on_fail, &format!("{path}.on_fail"))?,
        },
        LootModifierSpec::Discard => Function::Discard,
    })
}

fn with_container<T>(
    world: &Arc<SteelWorld>,
    pos: BlockPos,
    action: impl FnOnce(&dyn BlockEntity, &dyn RandomizableContainer) -> T,
) -> Result<T, String> {
    read_block(world, pos)?;
    let block_entity = world
        .get_block_entity(position(pos))
        .ok_or("no block entity at this position")?;
    let container = block_entity
        .as_randomizable_container()
        .ok_or("block entity is not a randomizable container")?;
    Ok(action(&*block_entity, container))
}

pub(crate) fn container_loot(
    world: &Arc<SteelWorld>,
    pos: BlockPos,
) -> Result<Option<ContainerLoot>, String> {
    with_container(world, pos, |_, container| {
        container.loot_table().map(|loot| ContainerLoot {
            table: loot.loot_table().to_string().into(),
            seed: loot.seed(),
        })
    })
}

pub(crate) fn set_container_loot(
    world: &Arc<SteelWorld>,
    pos: BlockPos,
    loot: Option<ContainerLoot>,
) -> Result<(), String> {
    let loot = loot
        .map(|loot| {
            let key = parse_key(loot.table.as_str())?;
            if LOOT_TABLES.by_key(&key).is_none() {
                return Err(format!("unknown loot table {key}"));
            }
            Ok(SeededContainerLoot::new(key, loot.seed))
        })
        .transpose()?;
    with_container(world, pos, |block_entity, container| {
        container.set_loot_table(loot);
        block_entity.set_changed();
    })
}

/// Drops the pending loot first, so locking the inventory does not unpack it, then empties it.
pub(crate) fn clear_container(world: &Arc<SteelWorld>, pos: BlockPos) -> Result<(), String> {
    with_container(world, pos, |block_entity, container| {
        let inventory = block_entity
            .container_ref()
            .ok_or("block entity has no inventory")?;
        container.set_loot_table(None);
        block_entity.set_changed();
        let id = inventory.container_id();
        let mut guard =
            ContainerLockGuard::lock_all(&[&inventory]).map_err(|error| error.to_string())?;
        if let Some(items) = guard.get_mut(id)
            && items.clear_content() > 0
        {
            guard.set_changed(id);
        }
        Ok(())
    })?
}

#[cfg(test)]
mod tests {
    use steel_core::bootstrap::init_globals;
    use steel_registry::{item_stack::ItemStack, vanilla_blocks, vanilla_items};
    use steel_utils::ChunkPos;

    use super::*;
    use crate::{
        BlockState,
        host::{
            set_block,
            test_support::{fresh_test_world, insert_ready_full_chunk},
        },
    };

    const POS: BlockPos = BlockPos { x: 1, y: 64, z: 1 };

    fn loot(table: &str, seed: i64) -> ContainerLoot {
        ContainerLoot {
            table: table.into(),
            seed,
        }
    }

    /// D10: set, read back, reject unknown tables without changing anything, clear.
    #[test]
    fn container_loot_round_trips_and_rejects_bad_targets() -> Result<(), String> {
        init_globals();
        let fixture = fresh_test_world("container_loot");
        let world = &fixture.world;
        insert_ready_full_chunk(world, ChunkPos::new(0, 0));

        let missing = container_loot(world, POS).expect_err("air has no block entity");
        assert!(missing.contains("no block entity"), "{missing}");

        let chest = BlockState {
            id: vanilla_blocks::CHEST.default_state().0,
        };
        set_block(world, POS, chest)?;
        assert_eq!(container_loot(world, POS)?, None);

        let table = "minecraft:chests/simple_dungeon";
        set_container_loot(world, POS, Some(loot(table, 7)))?;
        assert_eq!(container_loot(world, POS)?, Some(loot(table, 7)));

        let unknown = set_container_loot(world, POS, Some(loot("demo:missing", 1)))
            .expect_err("unknown table");
        assert!(
            unknown.contains("unknown loot table demo:missing"),
            "{unknown}"
        );
        assert_eq!(container_loot(world, POS)?, Some(loot(table, 7)));

        set_container_loot(world, POS, None)?;
        assert_eq!(container_loot(world, POS)?, None);
        Ok(())
    }

    /// A full chest with pending loot ends empty without the loot being generated.
    #[test]
    fn clear_container_empties_items_and_drops_pending_loot() -> Result<(), String> {
        init_globals();
        let fixture = fresh_test_world("clear_container");
        let world = &fixture.world;
        insert_ready_full_chunk(world, ChunkPos::new(0, 0));
        let chest = BlockState {
            id: vanilla_blocks::CHEST.default_state().0,
        };
        set_block(world, POS, chest)?;
        let inventory = world
            .get_block_entity(position(POS))
            .and_then(|block_entity| block_entity.container_ref())
            .ok_or("chest has no inventory")?;
        let id = inventory.container_id();
        let count_items = || -> Result<i32, String> {
            let guard =
                ContainerLockGuard::lock_all(&[&inventory]).map_err(|error| error.to_string())?;
            let items = guard.get(id).ok_or("inventory not locked")?;
            Ok((0..items.get_container_size())
                .map(|slot| items.get_item(slot).count())
                .sum())
        };
        {
            let mut guard =
                ContainerLockGuard::lock_all(&[&inventory]).map_err(|error| error.to_string())?;
            guard.set_item(id, 0, ItemStack::new(&vanilla_items::ARROW));
        }
        set_container_loot(world, POS, Some(loot("minecraft:chests/simple_dungeon", 7)))?;

        clear_container(world, POS)?;
        assert_eq!(container_loot(world, POS)?, None);
        assert_eq!(count_items()?, 0, "pending loot was not unpacked");
        Ok(())
    }
}
