//! Loot tables registered as data, evaluated by the host like vanilla tables.
//!
//! The model mirrors vanilla's table → pool → entry → modifier/condition shape for
//! the kinds vanilla chest tables use. Keys are `namespace:path` identifiers; new
//! tables must use the extension's own name as namespace.

use core::fmt;

use stabby::{
    boxed::Box as ApiBox, option::Option as ApiOption, string::String as ApiString,
    vec::Vec as ApiVec,
};

use crate::items::ItemSpec;

/// A new loot table.
#[stabby::stabby]
#[derive(Debug, Clone, PartialEq)]
pub struct LootTableSpec {
    /// Table key, in the extension's own namespace.
    pub key: ApiString,
    /// Vanilla context parameter set, such as `minecraft:chest`.
    pub param_set: ApiString,
    /// Named random sequence; `None` makes seed 0 use the world's live loot random.
    pub random_sequence: ApiOption<ApiString>,
    /// Pools in evaluation order.
    pub pools: ApiVec<LootPoolSpec>,
    /// Table-level modifiers, applied to every pool's output.
    pub modifiers: ApiVec<LootModifierSpec>,
}

/// One pool: rolls picking weighted entries.
#[stabby::stabby]
#[derive(Debug, Clone, PartialEq)]
pub struct LootPoolSpec {
    /// Base roll count; a whole number.
    pub rolls: NumberSpec,
    /// Rolls added per point of luck; `Constant(0.0)` for none.
    pub bonus_rolls: NumberSpec,
    /// Weighted entries.
    pub entries: ApiVec<LootEntrySpec>,
    /// All must pass for the pool to roll.
    pub conditions: ApiVec<LootConditionSpec>,
    /// Applied to every item of this pool.
    pub modifiers: ApiVec<LootModifierSpec>,
}

/// One weighted pool entry.
#[stabby::stabby]
#[derive(Debug, Clone, PartialEq)]
pub struct LootEntrySpec {
    /// What the entry produces.
    pub kind: LootEntryKind,
    /// Base weight; vanilla's default is 1.
    pub weight: i32,
    /// Weight added per point of luck; vanilla's default is 0.
    pub quality: i32,
    /// All must pass for the entry to be a candidate.
    pub conditions: ApiVec<LootConditionSpec>,
    /// Applied to every item of this entry.
    pub modifiers: ApiVec<LootModifierSpec>,
}

impl LootEntrySpec {
    /// One `item` with `weight` and no conditions or modifiers. The count is
    /// always 1; use [`LootModifierSpec::SetCount`].
    #[must_use]
    pub fn item(item: ItemSpec, weight: i32) -> Self {
        Self::of(LootEntryKind::Item(item), weight)
    }

    /// Everything the table `key` produces, with `weight`.
    #[must_use]
    pub fn table(key: impl Into<ApiString>, weight: i32) -> Self {
        Self::of(LootEntryKind::Table(key.into()), weight)
    }

    /// Nothing, with `weight`.
    #[must_use]
    pub fn empty(weight: i32) -> Self {
        Self::of(LootEntryKind::Empty, weight)
    }

    const fn of(kind: LootEntryKind, weight: i32) -> Self {
        Self {
            kind,
            weight,
            quality: 0,
            conditions: ApiVec::new(),
            modifiers: ApiVec::new(),
        }
    }
}

/// What an entry produces.
#[stabby::stabby]
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LootEntryKind {
    /// One stack of this item; its count is ignored and set to 1.
    Item(ItemSpec),
    /// Nothing.
    Empty,
    /// Everything another table produces, vanilla or extension.
    Table(ApiString),
}

/// A number provider. Integer fields need whole numbers.
#[stabby::stabby]
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NumberSpec {
    /// A fixed value.
    Constant(f32),
    /// `minecraft:uniform`; inclusive for integer fields.
    Uniform {
        /// Lower bound.
        min: f32,
        /// Upper bound.
        max: f32,
    },
}

/// An item modifier.
#[stabby::stabby]
#[repr(C, u8)]
#[derive(Clone, PartialEq)]
pub enum LootModifierSpec {
    /// `minecraft:set_count`; at most 64.
    SetCount {
        /// New count, or the amount added.
        count: NumberSpec,
        /// Add to the current count instead of replacing it.
        add: bool,
    },
    /// `minecraft:set_damage`.
    SetDamage {
        /// Remaining durability fraction, or the fraction added.
        damage: NumberSpec,
        /// Add to the current fraction instead of replacing it.
        add: bool,
    },
    /// `minecraft:enchant_randomly`.
    EnchantRandomly {
        /// Candidates; every enchantment when `None`.
        options: ApiOption<KeySet>,
        /// Only enchantments the item accepts; vanilla's default is true.
        only_compatible: bool,
        /// Write the trade cost component when the context allows it.
        include_additional_cost_component: bool,
    },
    /// `minecraft:enchant_with_levels`.
    EnchantWithLevels {
        /// Enchanting levels spent.
        levels: NumberSpec,
        /// Candidates; every enchantment when `None`.
        options: ApiOption<KeySet>,
        /// Write the trade cost component when the context allows it.
        include_additional_cost_component: bool,
    },
    /// `minecraft:set_enchantments`.
    SetEnchantments {
        /// Enchantments and levels, in order.
        enchantments: ApiVec<EnchantmentAmount>,
        /// Add to existing levels instead of replacing them.
        add: bool,
    },
    /// `minecraft:set_potion`.
    SetPotion {
        /// Potion key.
        potion: ApiString,
    },
    /// `minecraft:set_stew_effect`. Steel does not run it yet; a table rolling
    /// it fails, as vanilla tables with it do.
    SetStewEffect {
        /// Effects, one chosen at random.
        effects: ApiVec<StewEffect>,
    },
    /// `minecraft:set_instrument`.
    SetInstrument {
        /// Candidate instruments.
        options: KeySet,
    },
    /// `minecraft:set_name`.
    SetName {
        /// Name as JSON text or plain text; `None` leaves the item unchanged.
        name: ApiOption<ApiString>,
        /// Component written; vanilla's default is `CustomName`.
        target: NameTarget,
    },
    /// `minecraft:set_ominous_bottle_amplifier`.
    SetOminousBottleAmplifier {
        /// Amplifier, clamped to the component's range.
        amplifier: NumberSpec,
    },
    /// `minecraft:exploration_map`. Rolling it needs chunk I/O, so the table
    /// only runs through resumable loot operations, as vanilla chests do.
    ExplorationMap {
        /// Structure tag searched for, such as `minecraft:on_treasure_maps`.
        destination: ApiString,
        /// Decoration key; vanilla's default is `minecraft:mansion`.
        decoration: ApiString,
        /// Map scale; vanilla's default is 2.
        zoom: u8,
        /// Search radius in chunks; vanilla's default is 50.
        search_radius: i32,
        /// Skip structures in generated chunks; vanilla's default is true.
        skip_existing_chunks: bool,
    },
    /// `minecraft:filtered`.
    Filtered {
        /// Test applied to the item.
        item_filter: ItemFilter,
        /// Applied when the filter matches.
        on_pass: ApiOption<ApiBox<LootModifierSpec>>,
        /// Applied otherwise.
        on_fail: ApiOption<ApiBox<LootModifierSpec>>,
    },
    /// `minecraft:discard`.
    Discard,
}

/// An enchantment and its level.
#[stabby::stabby]
#[derive(Debug, Clone, PartialEq)]
pub struct EnchantmentAmount {
    /// Enchantment key.
    pub enchantment: ApiString,
    /// Level; a whole number.
    pub levels: NumberSpec,
}

/// A suspicious stew effect.
#[stabby::stabby]
#[derive(Debug, Clone, PartialEq)]
pub struct StewEffect {
    /// Mob effect key.
    pub effect: ApiString,
    /// Duration in seconds; a whole number.
    pub duration: NumberSpec,
}

/// Component `SetName` writes.
#[stabby::stabby]
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NameTarget {
    /// `minecraft:custom_name`.
    #[default]
    CustomName,
    /// `minecraft:item_name`.
    ItemName,
}

/// Item tests `Filtered` supports.
#[stabby::stabby]
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemFilter {
    /// The item has a `minecraft:map_id` component.
    HasMapId,
}

/// A vanilla holder set: every entry of a tag, or listed keys.
#[stabby::stabby]
#[repr(C, u8)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeySet {
    /// Tag key without `#`, such as `minecraft:on_random_loot`.
    Tag(ApiString),
    /// Keys, in order.
    Keys(ApiVec<ApiString>),
}

/// A loot condition.
#[stabby::stabby]
#[repr(C, u8)]
#[derive(Clone, PartialEq)]
pub enum LootConditionSpec {
    /// `minecraft:random_chance`.
    RandomChance {
        /// Probability in 0–1.
        chance: NumberSpec,
    },
    /// `minecraft:inverted`.
    Inverted(ApiBox<LootConditionSpec>),
    /// `minecraft:location_check` with a biome predicate.
    LocationCheck {
        /// Biomes the position must be in.
        biomes: KeySet,
        /// Block offset from the origin on X.
        offset_x: i32,
        /// Block offset from the origin on Y.
        offset_y: i32,
        /// Block offset from the origin on Z.
        offset_z: i32,
    },
}

// `stabby::boxed::Box` has no `Debug`, so the two recursive enums format by hand.
fn boxed(value: &ApiOption<ApiBox<LootModifierSpec>>) -> Option<&LootModifierSpec> {
    value.as_ref().map(|value| &**value)
}

impl fmt::Debug for LootConditionSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RandomChance { chance } => f
                .debug_struct("RandomChance")
                .field("chance", chance)
                .finish(),
            Self::Inverted(term) => f.debug_tuple("Inverted").field(&**term).finish(),
            Self::LocationCheck {
                biomes,
                offset_x,
                offset_y,
                offset_z,
            } => f
                .debug_struct("LocationCheck")
                .field("biomes", biomes)
                .field("offset_x", offset_x)
                .field("offset_y", offset_y)
                .field("offset_z", offset_z)
                .finish(),
        }
    }
}

impl fmt::Debug for LootModifierSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetCount { count, add } => f
                .debug_struct("SetCount")
                .field("count", count)
                .field("add", add)
                .finish(),
            Self::SetDamage { damage, add } => f
                .debug_struct("SetDamage")
                .field("damage", damage)
                .field("add", add)
                .finish(),
            Self::EnchantRandomly {
                options,
                only_compatible,
                include_additional_cost_component,
            } => f
                .debug_struct("EnchantRandomly")
                .field("options", options)
                .field("only_compatible", only_compatible)
                .field(
                    "include_additional_cost_component",
                    include_additional_cost_component,
                )
                .finish(),
            Self::EnchantWithLevels {
                levels,
                options,
                include_additional_cost_component,
            } => f
                .debug_struct("EnchantWithLevels")
                .field("levels", levels)
                .field("options", options)
                .field(
                    "include_additional_cost_component",
                    include_additional_cost_component,
                )
                .finish(),
            Self::SetEnchantments { enchantments, add } => f
                .debug_struct("SetEnchantments")
                .field("enchantments", enchantments)
                .field("add", add)
                .finish(),
            Self::SetPotion { potion } => {
                f.debug_struct("SetPotion").field("potion", potion).finish()
            }
            Self::SetStewEffect { effects } => f
                .debug_struct("SetStewEffect")
                .field("effects", effects)
                .finish(),
            Self::SetInstrument { options } => f
                .debug_struct("SetInstrument")
                .field("options", options)
                .finish(),
            Self::SetName { name, target } => f
                .debug_struct("SetName")
                .field("name", name)
                .field("target", target)
                .finish(),
            Self::SetOminousBottleAmplifier { amplifier } => f
                .debug_struct("SetOminousBottleAmplifier")
                .field("amplifier", amplifier)
                .finish(),
            Self::ExplorationMap {
                destination,
                decoration,
                zoom,
                search_radius,
                skip_existing_chunks,
            } => f
                .debug_struct("ExplorationMap")
                .field("destination", destination)
                .field("decoration", decoration)
                .field("zoom", zoom)
                .field("search_radius", search_radius)
                .field("skip_existing_chunks", skip_existing_chunks)
                .finish(),
            Self::Filtered {
                item_filter,
                on_pass,
                on_fail,
            } => f
                .debug_struct("Filtered")
                .field("item_filter", item_filter)
                .field("on_pass", &boxed(on_pass))
                .field("on_fail", &boxed(on_fail))
                .finish(),
            Self::Discard => f.write_str("Discard"),
        }
    }
}

/// Pending loot of a container.
#[stabby::stabby]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerLoot {
    /// Table key.
    pub table: ApiString,
    /// Seed; 0 uses the table's random sequence or the world's live loot random.
    pub seed: i64,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "World bindings consistently borrow their capability handle"
)]
#[stabby::host_api]
/// Loot table registration and container loot.
pub mod api {
    #[cfg(feature = "host")]
    use stabby::string::String as ApiString;
    use stabby::{option::Option as ApiOption, str::Str, vec::Vec as ApiVec};

    use super::{ContainerLoot, LootPoolSpec, LootTableSpec};
    #[cfg(feature = "host")]
    use crate::host::loot as host;
    use crate::{ApiResult, BlockPos, World, content::ContentRegistry};

    impl<'a> ContentRegistry<'a> {
        /// Registers a new table. Its key must use this extension's namespace.
        /// Tables are validated together with all other registrations before
        /// the registry freezes; errors fail startup naming the table and path.
        pub fn register_loot_table(&mut self, spec: LootTableSpec) -> ApiResult<()> {
            host::register_table(self.host_mut(), spec)
                .map_err(ApiString::from)
                .into()
        }

        /// Appends pools to any table, vanilla or extension. They run after its
        /// own pools and through its table-level modifiers. The key is checked
        /// before the registry freezes, so it may name a table registered later.
        pub fn add_loot_pools(
            &mut self,
            table: Str<'_>,
            pools: ApiVec<LootPoolSpec>,
        ) -> ApiResult<()> {
            host::add_pools(self.host_mut(), table.as_str(), pools)
                .map_err(ApiString::from)
                .into()
        }
    }

    impl<'a> World<'a> {
        /// Pending loot of the randomizable container at a loaded position;
        /// `None` once generated or never set.
        pub fn container_loot(&self, pos: BlockPos) -> ApiResult<ApiOption<ContainerLoot>> {
            host::container_loot(self.host(), pos)
                .map(ApiOption::from)
                .map_err(ApiString::from)
                .into()
        }

        /// Sets or clears the pending loot of the randomizable container at a
        /// loaded position and marks it for saving. On error nothing changes.
        pub fn set_container_loot(
            &self,
            pos: BlockPos,
            loot: ApiOption<ContainerLoot>,
        ) -> ApiResult<()> {
            host::set_container_loot(self.host(), pos, loot.into())
                .map_err(ApiString::from)
                .into()
        }

        /// Empties the randomizable container at a loaded position and drops its
        /// pending loot without generating it.
        pub fn clear_container(&self, pos: BlockPos) -> ApiResult<()> {
            host::clear_container(self.host(), pos)
                .map_err(ApiString::from)
                .into()
        }
    }
}
