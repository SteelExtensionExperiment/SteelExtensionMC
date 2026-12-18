//! Evaluates registered pools in the order the compiled vanilla code uses, so a
//! table gives the same items and consumes the same random values either way.

use steel_registry::{
    REGISTRY, RegistryExt, TaggedRegistryExt,
    biome::BiomeRef,
    enchantment::{Enchantment, EnchantmentRef},
    item_stack::ItemStack,
};
use steel_utils::Identifier;

use super::{
    FloatProvider, IntProvider, ItemFilter, LootConditionSpec, LootEntryKind, LootEntrySpec,
    LootFunctionSpec, LootModifierSpec, LootPoolSpec, RegistrySet,
};
use crate::loot::{
    LOOT_TABLES, LootAsyncOutput, LootContext, LootFuture, LootOutput, LootTableRef,
    OperationError, OperationResult, enchanting,
    exploration_map::{ExplorationMap, structure_tag},
    modifiers,
    numbers::{luck_weight, pool_rolls, uniform_float, uniform_int, weighted_index},
    predicates::{location_check, random_chance},
};

const MAP_ID_COMPONENT: Identifier = Identifier::vanilla_static("map_id");

/// A registered table's pools and table-level modifiers.
pub(in crate::loot) struct RegisteredPools {
    /// Pools in evaluation order.
    pub pools: Vec<LootPoolSpec>,
    /// Applied to every item of the table, appended pools included.
    pub modifiers: Vec<LootModifierSpec>,
}

fn int(provider: IntProvider, ctx: &mut LootContext<'_>) -> i32 {
    match provider {
        IntProvider::Constant(value) => value,
        IntProvider::Uniform { min, max } => uniform_int(ctx.rng, min, max),
    }
}

fn float(provider: FloatProvider, ctx: &mut LootContext<'_>) -> f32 {
    match provider {
        FloatProvider::Constant(value) => value,
        FloatProvider::Uniform { min, max } => uniform_float(ctx.rng, min, max),
    }
}

fn condition(condition: &LootConditionSpec, ctx: &mut LootContext<'_>) -> OperationResult<bool> {
    match condition {
        LootConditionSpec::RandomChance(chance) => {
            let chance = float(*chance, ctx);
            Ok(random_chance(ctx.rng, chance))
        }
        LootConditionSpec::Inverted(term) => Ok(!self::condition(term, ctx)?),
        LootConditionSpec::LocationCheck { biomes, offset } => match biomes {
            None => location_check(ctx, *offset, None),
            Some(RegistrySet::Tag(tag)) => location_check(
                ctx,
                *offset,
                Some(&|biome: BiomeRef| REGISTRY.biomes.is_in_tag(biome, tag)),
            ),
            Some(RegistrySet::Entries(entries)) => location_check(
                ctx,
                *offset,
                Some(&|biome: BiomeRef| entries.contains(&biome)),
            ),
        },
    }
}

/// Vanilla `all_of`: stops at the first failing condition.
fn conditions(
    conditions: &[LootConditionSpec],
    ctx: &mut LootContext<'_>,
) -> OperationResult<bool> {
    for term in conditions {
        if !condition(term, ctx)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn enchantments(
    options: Option<&RegistrySet<Enchantment>>,
) -> Box<dyn Iterator<Item = EnchantmentRef> + '_> {
    match options {
        None => Box::new(
            REGISTRY
                .enchantments
                .iter()
                .map(|(_, enchantment)| enchantment),
        ),
        Some(RegistrySet::Tag(tag)) => Box::new(REGISTRY.enchantments.iter_tag(tag)),
        Some(RegistrySet::Entries(entries)) => Box::new(entries.iter().copied()),
    }
}

/// Applies every modifier kind that never suspends.
fn apply_function(
    function: &LootFunctionSpec,
    ctx: &mut LootContext<'_>,
    item: &mut ItemStack,
) -> OperationResult<()> {
    match function {
        LootFunctionSpec::SetCount { count, add } => {
            let count = int(*count, ctx);
            modifiers::set_count(item, count, *add);
        }
        LootFunctionSpec::SetDamage { damage, add } => {
            if modifiers::can_set_damage(item) {
                let damage = float(*damage, ctx);
                modifiers::set_damage(item, damage, *add);
            }
        }
        LootFunctionSpec::EnchantRandomly {
            options,
            only_compatible,
            include_additional_cost_component,
        } => {
            let include =
                *include_additional_cost_component && ctx.additional_cost_component_allowed;
            enchanting::enchant_randomly(
                ctx.rng,
                item,
                enchantments(options.as_ref()),
                *only_compatible,
                include,
            );
        }
        LootFunctionSpec::EnchantWithLevels {
            levels,
            options,
            include_additional_cost_component,
        } => {
            let levels = int(*levels, ctx);
            let include =
                *include_additional_cost_component && ctx.additional_cost_component_allowed;
            enchanting::enchant_with_levels(
                ctx.rng,
                item,
                levels,
                enchantments(options.as_ref()),
                include,
            );
        }
        LootFunctionSpec::SetEnchantments { enchantments, add } => {
            if modifiers::prepare_set_enchantments(item) {
                for (enchantment, level) in enchantments {
                    let level = int(*level, ctx);
                    modifiers::set_enchantment(item, enchantment.key.clone(), level, *add);
                }
            }
        }
        LootFunctionSpec::SetPotion(potion) => modifiers::set_potion(item, potion),
        LootFunctionSpec::SetStewEffect => {
            ctx.unsupported::<()>("minecraft:set_stew_effect")?;
        }
        LootFunctionSpec::SetInstrument(options) => {
            let options = match options {
                RegistrySet::Tag(tag) => {
                    let Some(instruments) = REGISTRY.instruments.get_tag(tag) else {
                        return ctx.unsupported("missing instrument tag");
                    };
                    instruments
                }
                RegistrySet::Entries(entries) => entries.clone(),
            };
            modifiers::set_instrument(ctx.rng, item, &options);
        }
        LootFunctionSpec::SetName { name, target } => {
            if let Some(name) = name {
                modifiers::set_name(item, *target, name.clone());
            }
        }
        LootFunctionSpec::SetOminousBottleAmplifier(amplifier) => {
            let amplifier = int(*amplifier, ctx);
            modifiers::set_ominous_bottle_amplifier(item, amplifier);
        }
        // Tables with an exploration map are resumable-only, so the direct path
        // fails before running them.
        LootFunctionSpec::ExplorationMap { .. } => {
            return ctx.unsupported("minecraft:exploration_map outside a resumable operation");
        }
        LootFunctionSpec::Filtered {
            item_filter,
            on_pass,
            on_fail,
        } => {
            let branch = if filter_matches(item_filter, item) {
                on_pass
            } else {
                on_fail
            };
            apply_modifiers(branch, ctx, item)?;
        }
        LootFunctionSpec::Discard => modifiers::discard(item),
    }
    Ok(())
}

fn filter_matches(filter: &ItemFilter, item: &ItemStack) -> bool {
    match filter {
        ItemFilter::HasMapId => item.has_component(&MAP_ID_COMPONENT),
    }
}

/// Applies modifiers in order; each runs only when its conditions pass.
pub(in crate::loot) fn apply_modifiers(
    modifiers: &[LootModifierSpec],
    ctx: &mut LootContext<'_>,
    item: &mut ItemStack,
) -> OperationResult<()> {
    for modifier in modifiers {
        if conditions(&modifier.conditions, ctx)? {
            apply_function(&modifier.function, ctx, item)?;
        }
    }
    Ok(())
}

/// Resumable form of [`apply_modifiers`]; only exploration maps suspend.
pub(in crate::loot) fn apply_modifiers_async<'a>(
    modifiers: &'a [LootModifierSpec],
    ctx: &'a mut LootContext<'_>,
    item: &'a mut ItemStack,
) -> LootFuture<'a> {
    Box::pin(async move {
        for modifier in modifiers {
            if !conditions(&modifier.conditions, ctx)? {
                continue;
            }
            match &modifier.function {
                LootFunctionSpec::ExplorationMap {
                    destination,
                    decoration,
                    zoom,
                    search_radius,
                    skip_existing_chunks,
                } => {
                    let destinations = match destination {
                        RegistrySet::Tag(tag) => structure_tag(tag)?,
                        RegistrySet::Entries(entries) => entries.clone(),
                    };
                    ExplorationMap {
                        destinations,
                        decoration,
                        zoom: *zoom,
                        search_radius: *search_radius,
                        skip_existing_chunks: *skip_existing_chunks,
                    }
                    .apply(ctx, item)
                    .await?;
                }
                LootFunctionSpec::Filtered {
                    item_filter,
                    on_pass,
                    on_fail,
                } => {
                    let branch = if filter_matches(item_filter, item) {
                        on_pass
                    } else {
                        on_fail
                    };
                    apply_modifiers_async(branch, ctx, item).await?;
                }
                function => apply_function(function, ctx, item)?,
            }
        }
        Ok(())
    })
}

/// Collects one roll's candidates, evaluating entry conditions in order.
fn candidates<'p>(
    entries: &'p [LootEntrySpec],
    ctx: &mut LootContext<'_>,
) -> OperationResult<(Vec<&'p LootEntrySpec>, Vec<i32>)> {
    let mut chosen = Vec::new();
    let mut weights = Vec::new();
    for entry in entries {
        if conditions(&entry.conditions, ctx)? {
            weights.push(luck_weight(entry.weight, entry.quality, ctx.luck));
            chosen.push(entry);
        }
    }
    Ok((chosen, weights))
}

fn table(key: &Identifier) -> OperationResult<LootTableRef> {
    LOOT_TABLES
        .by_key(key)
        .ok_or_else(|| OperationError::MissingTable(key.clone()))
}

fn emit_entry(
    entry: &LootEntrySpec,
    ctx: &mut LootContext<'_>,
    output: &mut LootOutput<'_>,
) -> OperationResult<()> {
    let mut decorated = |ctx: &mut LootContext<'_>, mut item: ItemStack| {
        apply_modifiers(&entry.modifiers, ctx, &mut item)?;
        output(ctx, item)
    };
    match &entry.kind {
        LootEntryKind::Item(item) => decorated(ctx, item.clone()),
        LootEntryKind::Empty => Ok(()),
        LootEntryKind::Table(key) => table(key)?.emit_raw(ctx, &mut decorated),
    }
}

/// Runs pools on the direct path.
pub(in crate::loot) fn emit_pools(
    pools: &[LootPoolSpec],
    ctx: &mut LootContext<'_>,
    output: &mut LootOutput<'_>,
) -> OperationResult<()> {
    for pool in pools {
        if !conditions(&pool.conditions, ctx)? {
            continue;
        }
        let rolls = int(pool.rolls, ctx);
        let bonus = float(pool.bonus_rolls, ctx);
        let mut decorated = |ctx: &mut LootContext<'_>, mut item: ItemStack| {
            apply_modifiers(&pool.modifiers, ctx, &mut item)?;
            output(ctx, item)
        };
        for _ in 0..pool_rolls(rolls, bonus, ctx.luck) {
            let (entries, weights) = candidates(&pool.entries, ctx)?;
            if let Some(index) = weighted_index(&weights, ctx.rng) {
                emit_entry(entries[index], ctx, &mut decorated)?;
            }
        }
    }
    Ok(())
}

/// An output stage applying registered modifiers before its parent.
pub(in crate::loot) struct ModifiedOutput<'o> {
    output: &'o mut dyn LootAsyncOutput,
    modifiers: &'o [LootModifierSpec],
}

impl<'o> ModifiedOutput<'o> {
    pub(in crate::loot) const fn new(
        output: &'o mut dyn LootAsyncOutput,
        modifiers: &'o [LootModifierSpec],
    ) -> Self {
        Self { output, modifiers }
    }
}

impl LootAsyncOutput for ModifiedOutput<'_> {
    fn emit<'a>(&'a mut self, ctx: &'a mut LootContext<'_>, mut item: ItemStack) -> LootFuture<'a> {
        Box::pin(async move {
            apply_modifiers_async(self.modifiers, ctx, &mut item).await?;
            self.output.emit(ctx, item).await
        })
    }
}

/// Runs pools on the resumable path.
pub(in crate::loot) fn emit_pools_async<'a>(
    pools: &'a [LootPoolSpec],
    ctx: &'a mut LootContext<'_>,
    output: &'a mut dyn LootAsyncOutput,
) -> LootFuture<'a> {
    Box::pin(async move {
        for pool in pools {
            if !conditions(&pool.conditions, ctx)? {
                continue;
            }
            let rolls = int(pool.rolls, ctx);
            let bonus = float(pool.bonus_rolls, ctx);
            let mut decorated = ModifiedOutput::new(&mut *output, &pool.modifiers);
            for _ in 0..pool_rolls(rolls, bonus, ctx.luck) {
                let (entries, weights) = candidates(&pool.entries, ctx)?;
                let Some(index) = weighted_index(&weights, ctx.rng) else {
                    continue;
                };
                let entry = entries[index];
                let mut entry_output = ModifiedOutput::new(&mut decorated, &entry.modifiers);
                match &entry.kind {
                    LootEntryKind::Item(item) => entry_output.emit(ctx, item.clone()).await?,
                    LootEntryKind::Empty => {}
                    LootEntryKind::Table(key) => {
                        table(key)?.emit_raw_async(ctx, &mut entry_output).await?;
                    }
                }
            }
        }
        Ok(())
    })
}
