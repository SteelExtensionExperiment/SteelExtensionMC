//! Item modifier operations shared by compiled and registered loot tables.
use text_components::TextComponent;

use steel_registry::data_components::vanilla_components::{
    CUSTOM_NAME, INSTRUMENT, ITEM_NAME, POTION_CONTENTS, PotionContents,
};
use steel_registry::data_components::{InstrumentComponent, OminousBottleAmplifier};
use steel_registry::enchantment::Enchantment;
use steel_registry::instrument::InstrumentRef;
use steel_registry::item_stack::ItemStack;
use steel_registry::potion::PotionRef;
use steel_registry::recipe::{SingleItemRecipeInput, vanilla_recipe_types};
use steel_registry::{REGISTRY, RegistryHolder, vanilla_items};
use steel_utils::{Identifier, random::Random};

/// The supported custom-name projection of a block entity's collected components.
pub(super) fn copy_block_entity_name(
    ctx: &super::LootContext<'_>,
    item: &mut ItemStack,
) -> super::OperationResult<()> {
    let Some(block_entity) = ctx.block_entity else {
        return Ok(());
    };
    // TODO: Use collected block-entity components for custom-name copying,
    // including entities without Nameable and absent-name no-op behavior.
    let Some(nameable) = block_entity.as_nameable() else {
        return ctx.unsupported("copy_components/block_entity custom name");
    };
    if let Some(name) = nameable.custom_name() {
        item.set(CUSTOM_NAME, name);
    }
    Ok(())
}

pub(super) fn set_enchantment(item: &mut ItemStack, key: Identifier, level: i32, add: bool) {
    let Some(enchantments) = item.get_enchantments_for_crafting() else {
        return;
    };
    let base = if add {
        enchantments.get_level(&key) as i32
    } else {
        0
    };
    item.set_enchantments(
        &[(
            key,
            base.wrapping_add(level)
                .clamp(0, Enchantment::MAX_LEVEL as i32) as u32,
        )],
        false,
    );
}

pub(super) fn set_potion(item: &mut ItemStack, potion: PotionRef) {
    let contents = item.get_or_default(POTION_CONTENTS, PotionContents::empty());
    item.set(POTION_CONTENTS, contents.with_potion(potion));
}

/// Sets a damageable item's remaining durability to the `damage` fraction,
/// added to its current fraction when `add` is set.
pub(super) fn set_damage(item: &mut ItemStack, damage: f32, add: bool) {
    // Vanilla evaluates this provider with `getFloat`, which maps non-finite results to zero.
    let damage = if damage.is_finite() { damage } else { 0.0 };
    let max_damage = item.get_max_damage();
    let base = if add {
        1.0 - item.get_damage_value() as f32 / max_damage as f32
    } else {
        0.0
    };
    let pct = 1.0 - steel_math::clamp_f32(damage + base, 0.0, 1.0);
    item.set_damage_value((pct * max_damage as f32).floor() as i32);
}

pub(super) fn smelt(item: &mut ItemStack, use_input_count: bool) {
    if item.is_empty() {
        return;
    }
    let input = SingleItemRecipeInput::new(item.copy_with_count(item.count()));
    let Some(recipe) = REGISTRY
        .recipes
        .find_match(&vanilla_recipe_types::SMELTING, &input)
    else {
        log::warn!(
            "Couldn't smelt {} because there is no smelting recipe",
            item.item.key
        );
        return;
    };
    let mut result = recipe.data().result.create();
    if result.is_empty() {
        return;
    }
    let count = if use_input_count { item.count() } else { 1 };
    result.set_count(
        count
            .wrapping_mul(result.count())
            .min(result.max_stack_size()),
    );
    *item = result;
}

pub(super) fn uniform_bonus(
    item: &mut ItemStack,
    random: &mut (dyn Random + Send),
    level: i32,
    multiplier: i32,
) {
    let bonus = random.next_i32_bounded(multiplier * level + 1);
    item.set_count(item.count().wrapping_add(bonus));
}

/// Vanilla `SetItemCountFunction`.
pub(super) fn set_count(item: &mut ItemStack, count: i32, add: bool) {
    item.set_count(if add {
        item.count().wrapping_add(count)
    } else {
        count
    });
}

/// Vanilla `SetOminousBottleAmplifierFunction`, clamped to the component's range.
pub(super) fn set_ominous_bottle_amplifier(item: &mut ItemStack, amplifier: i32) {
    item.set_ominous_bottle_amplifier(amplifier.clamp(
        OminousBottleAmplifier::MIN_AMPLIFIER,
        OminousBottleAmplifier::MAX_AMPLIFIER,
    ));
}

/// Vanilla `SetInstrumentFunction`: one random option, none when empty.
pub(super) fn set_instrument(
    random: &mut (dyn Random + Send),
    item: &mut ItemStack,
    options: &[InstrumentRef],
) {
    if options.is_empty() {
        return;
    }
    let index = random.next_i32_bounded(options.len() as i32) as usize;
    item.set(
        INSTRUMENT,
        InstrumentComponent::new(RegistryHolder::reference(options[index])),
    );
}

/// Whether `SetItemDamageFunction` applies. Vanilla only evaluates the damage
/// provider for damageable items, so others must not consume loot RNG.
pub(super) fn can_set_damage(item: &ItemStack) -> bool {
    if item.is_damageable_item() {
        return true;
    }
    log::warn!(
        "Couldn't set damage of loot item {} {}",
        item.count(),
        item.item().key
    );
    false
}

/// Prepares `SetEnchantmentsFunction`: a book becomes an enchanted book. Returns
/// whether the item accepts enchantments; level providers run only when it does.
pub(super) fn prepare_set_enchantments(item: &mut ItemStack) -> bool {
    if item.is(&vanilla_items::BOOK) {
        item.set_item(&vanilla_items::ENCHANTED_BOOK.key);
    }
    item.get_enchantments_for_crafting().is_some()
}

/// The item component `SetNameFunction` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameTarget {
    /// `custom_name`, vanilla's default.
    CustomName,
    /// `item_name`.
    ItemName,
}

/// Vanilla `SetNameFunction` with a static name.
pub(super) fn set_name(item: &mut ItemStack, target: NameTarget, name: TextComponent) {
    match target {
        NameTarget::CustomName => item.set(CUSTOM_NAME, name),
        NameTarget::ItemName => item.set(ITEM_NAME, name),
    }
}

/// Vanilla `DiscardItem`.
pub(super) fn discard(item: &mut ItemStack) {
    *item = ItemStack::empty();
}
