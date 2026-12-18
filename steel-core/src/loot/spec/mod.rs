//! Loot tables registered as data at startup and evaluated by the host.
//!
//! The model mirrors vanilla's table → pool → entry → modifier/condition shape for
//! the kinds vanilla chest tables use. Every kind runs through the same runtime
//! helpers as the compiled vanilla tables, so both produce identical results.

mod eval;
#[cfg(test)]
mod tests;
mod validate;

use text_components::TextComponent;

use steel_registry::{
    biome::Biome, enchantment::Enchantment, enchantment::EnchantmentRef, instrument::Instrument,
    item_stack::ItemStack, map_decoration_type::MapDecorationTypeRef, potion::PotionRef,
    structure::StructureData,
};
use steel_utils::Identifier;

use super::NameTarget;
pub(super) use eval::{
    ModifiedOutput, RegisteredPools, apply_modifiers, emit_pools, emit_pools_async,
};
pub(super) use validate::{resumable_tables, validate_batches};

/// Largest stack count a registered `set_count` may produce.
pub const MAX_SET_COUNT: i32 = 64;

/// Vanilla integer number provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntProvider {
    /// A fixed value.
    Constant(i32),
    /// `minecraft:uniform`, inclusive.
    Uniform {
        /// Lower bound.
        min: i32,
        /// Upper bound.
        max: i32,
    },
}

/// Vanilla float number provider.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FloatProvider {
    /// A fixed value.
    Constant(f32),
    /// `minecraft:uniform`.
    Uniform {
        /// Lower bound.
        min: f32,
        /// Upper bound.
        max: f32,
    },
}

/// A vanilla holder set: a tag or an explicit list.
#[derive(Debug)]
pub enum RegistrySet<T: 'static> {
    /// Every entry of a tag, in tag order.
    Tag(Identifier),
    /// These entries, in order.
    Entries(Vec<&'static T>),
}

/// A loot table registered as data.
#[derive(Debug)]
pub struct LootTableSpec {
    /// Table key, in the registering extension's namespace.
    pub key: Identifier,
    /// Vanilla context parameter set, such as `minecraft:chest`.
    pub param_set: Identifier,
    /// Named random sequence; `None` makes seed 0 use the world's live loot random.
    pub random_sequence: Option<Identifier>,
    /// Pools in evaluation order.
    pub pools: Vec<LootPoolSpec>,
    /// Table-level modifiers, applied to every pool's output.
    pub modifiers: Vec<LootModifierSpec>,
}

/// One pool of a registered table.
#[derive(Debug)]
pub struct LootPoolSpec {
    /// Base roll count.
    pub rolls: IntProvider,
    /// Rolls added per point of luck.
    pub bonus_rolls: FloatProvider,
    /// Weighted entries.
    pub entries: Vec<LootEntrySpec>,
    /// All must pass for the pool to roll.
    pub conditions: Vec<LootConditionSpec>,
    /// Applied to every item of this pool.
    pub modifiers: Vec<LootModifierSpec>,
}

/// One weighted pool entry.
#[derive(Debug)]
pub struct LootEntrySpec {
    /// What the entry produces.
    pub kind: LootEntryKind,
    /// Base weight.
    pub weight: i32,
    /// Weight added per point of luck.
    pub quality: i32,
    /// All must pass for the entry to be a candidate.
    pub conditions: Vec<LootConditionSpec>,
    /// Applied to every item of this entry.
    pub modifiers: Vec<LootModifierSpec>,
}

/// What an entry produces.
#[derive(Debug)]
pub enum LootEntryKind {
    /// One stack of this item, count 1 (vanilla `LootItem`).
    Item(ItemStack),
    /// Nothing.
    Empty,
    /// Everything another registered table produces (vanilla `NestedLootTable`).
    Table(Identifier),
}

/// An item modifier and the conditions it runs under.
#[derive(Debug)]
pub struct LootModifierSpec {
    /// The modifier.
    pub function: LootFunctionSpec,
    /// All must pass for the modifier to run.
    pub conditions: Vec<LootConditionSpec>,
}

/// Item modifier kinds.
#[derive(Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "built once per registered table at startup"
)]
pub enum LootFunctionSpec {
    /// `minecraft:set_count`.
    SetCount {
        /// New count, or the amount added.
        count: IntProvider,
        /// Add to the current count instead of replacing it.
        add: bool,
    },
    /// `minecraft:set_damage`.
    SetDamage {
        /// Remaining durability fraction, or the fraction added.
        damage: FloatProvider,
        /// Add to the current fraction instead of replacing it.
        add: bool,
    },
    /// `minecraft:enchant_randomly`.
    EnchantRandomly {
        /// Candidates; every enchantment when `None`.
        options: Option<RegistrySet<Enchantment>>,
        /// Only enchantments the item accepts (books accept all).
        only_compatible: bool,
        /// Write the trade cost component when the context allows it.
        include_additional_cost_component: bool,
    },
    /// `minecraft:enchant_with_levels`.
    EnchantWithLevels {
        /// Enchanting levels spent.
        levels: IntProvider,
        /// Candidates; every enchantment when `None`.
        options: Option<RegistrySet<Enchantment>>,
        /// Write the trade cost component when the context allows it.
        include_additional_cost_component: bool,
    },
    /// `minecraft:set_enchantments`.
    SetEnchantments {
        /// Enchantments and their levels, in order.
        enchantments: Vec<(EnchantmentRef, IntProvider)>,
        /// Add to existing levels instead of replacing them.
        add: bool,
    },
    /// `minecraft:set_potion`.
    SetPotion(PotionRef),
    /// `minecraft:set_stew_effect`; unsupported, like the compiled modifier.
    SetStewEffect,
    /// `minecraft:set_instrument`.
    SetInstrument(RegistrySet<Instrument>),
    /// `minecraft:set_name` with a static name.
    SetName {
        /// The name; `None` leaves the item unchanged.
        name: Option<TextComponent>,
        /// Component written.
        target: NameTarget,
    },
    /// `minecraft:set_ominous_bottle_amplifier`.
    SetOminousBottleAmplifier(IntProvider),
    /// `minecraft:exploration_map`.
    ExplorationMap {
        /// Structures searched for.
        destination: RegistrySet<StructureData>,
        /// Decoration marking the target.
        decoration: MapDecorationTypeRef,
        /// Map scale.
        zoom: i8,
        /// Search radius in chunks.
        search_radius: i32,
        /// Skip structures in chunks that were already generated.
        skip_existing_chunks: bool,
    },
    /// `minecraft:filtered`.
    Filtered {
        /// Test applied to the item.
        item_filter: ItemFilter,
        /// Applied when the filter matches.
        on_pass: Vec<LootModifierSpec>,
        /// Applied otherwise.
        on_fail: Vec<LootModifierSpec>,
    },
    /// `minecraft:discard`.
    Discard,
}

/// Item predicates `filtered` supports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemFilter {
    /// The item has a `minecraft:map_id` component.
    HasMapId,
}

/// Condition kinds.
#[derive(Debug)]
pub enum LootConditionSpec {
    /// `minecraft:random_chance`.
    RandomChance(FloatProvider),
    /// `minecraft:inverted`.
    Inverted(Box<LootConditionSpec>),
    /// `minecraft:location_check` with an optional biome predicate.
    LocationCheck {
        /// Biomes the position must be in; any position when `None`.
        biomes: Option<RegistrySet<Biome>>,
        /// Block offset from the origin.
        offset: [i32; 3],
    },
}

/// Extension tables and appended pools of one registration, validated together.
pub struct LootRegistrationBatch {
    /// Namespace every new key must use.
    pub namespace: String,
    /// New tables.
    pub tables: Vec<LootTableSpec>,
    /// Pools appended to existing tables, by key.
    pub appended: Vec<(Identifier, Vec<LootPoolSpec>)>,
}
