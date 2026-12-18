//! Atomic conditional inventory swaps and native stack construction.
use super::*;

pub(crate) fn checked_stack(spec: &ItemSpec) -> Result<ItemStack, String> {
    let stack = to_stack(&REGISTRY, spec)?;
    if stack.count() != spec.count
        || stack.count() > stack.max_stack_size()
        || (stack.is_empty() && spec != &ItemSpec::empty())
    {
        return Err("invalid item stack count".into());
    }
    Ok(stack)
}

pub(crate) fn dyed(stack: &ItemStack, dye: &str) -> Result<ItemStack, String> {
    use steel_registry::{
        data_components::{components::DyedItemColor, vanilla_components::DYED_COLOR},
        dye_color::DyeColor,
    };
    let color = DyeColor::from_serialized_name(dye).ok_or_else(|| format!("unknown dye {dye}"))?;
    let mut item = stack.copy_with_count(stack.count());
    item.set(
        DYED_COLOR,
        DyedItemColor::new(color.texture_diffuse_color()),
    );
    Ok(item)
}

pub(crate) fn with_effect(stack: &ItemStack, effect: &Effect) -> Result<ItemStack, String> {
    use steel_registry::{
        data_components::{components::PotionContents, vanilla_components::POTION_CONTENTS},
        mob_effect::instance::MobEffectInstance,
    };
    let key: Identifier = effect.key.as_str().parse().map_err(str::to_owned)?;
    let effect_type = REGISTRY
        .mob_effects
        .by_key(&key)
        .ok_or_else(|| format!("unknown effect {key}"))?;
    let effect = MobEffectInstance::new(
        effect_type,
        effect.duration,
        effect.amplifier,
        effect.ambient,
        effect.particles,
        effect.icon,
        None,
    );
    let mut item = stack.copy_with_count(stack.count());
    let contents = item
        .get(POTION_CONTENTS)
        .cloned()
        .unwrap_or_else(PotionContents::empty);
    let mut custom = contents.custom_effects().to_vec();
    custom.push(effect);
    item.set(
        POTION_CONTENTS,
        PotionContents::new(
            contents.potion(),
            contents.custom_color(),
            custom,
            contents.custom_name().map(str::to_owned),
        ),
    );
    Ok(item)
}

pub(crate) fn enchanted(stack: &ItemStack, key: &str, level: u32) -> Result<ItemStack, String> {
    let id: Identifier = key.parse().map_err(str::to_owned)?;
    if REGISTRY.enchantments.by_key(&id).is_none() {
        return Err(format!("unknown enchantment {id}"));
    }
    let mut item = stack.copy_with_count(stack.count());
    item.upgrade_enchantment(id, level);
    Ok(item)
}

pub(crate) fn capture_slot(
    server: &CoreServer,
    id: PlayerId,
    slot: i32,
) -> Result<ItemStack, String> {
    let index = slot_index(slot)?;
    let player = find(server, id)?;
    let inventory = player.inventory.lock();
    let item = inventory.get_item(index);
    Ok(item.copy_with_count(item.count()))
}

pub(crate) fn exchange_inventory(
    server: &CoreServer,
    id: PlayerId,
    price: ItemStack,
    reward: ItemStack,
    slots: ApiVec<ExchangeSlot>,
) -> Result<ExchangeOutcome, String> {
    let mut replacements = Vec::with_capacity(slots.len());
    let mut seen = [false; INVENTORY_SLOTS];
    for edit in slots {
        let index = slot_index(edit.slot)?;
        if std::mem::replace(&mut seen[index], true) {
            return Err(format!("duplicate replacement for slot {index}"));
        }
        replacements.push((
            index,
            edit.expected.into_host(),
            edit.replacement.into_host(),
        ));
    }
    let player = find(server, id)?;
    let outcome = exchange(&mut player.inventory.lock(), &price, reward, replacements)?;
    if outcome == ExchangeOutcome::Completed {
        changed(&player);
    }
    Ok(outcome)
}

fn exchange(
    inventory: &mut PlayerInventory,
    price: &ItemStack,
    mut reward: ItemStack,
    replacements: Vec<(usize, ItemStack, ItemStack)>,
) -> Result<ExchangeOutcome, String> {
    for (index, expected, _) in &replacements {
        if !ItemStack::matches(inventory.get_item(*index), expected) {
            return Err(format!("inventory slot {index} has changed"));
        }
        if !price.is_empty() && ItemStack::is_same_item_same_components(expected, price) {
            return Err(format!("replacement overlaps payment in slot {index}"));
        }
    }
    let result = inventory.try_edit_slots(|staged| {
        let mut needed = price.count();
        for slot in (0..PlayerInventory::INVENTORY_SIZE).chain([PlayerInventory::SLOT_OFFHAND]) {
            if needed == 0 {
                break;
            }
            let item = staged.get_item_mut(slot);
            if ItemStack::is_same_item_same_components(item, price) {
                let debit = item.count().min(needed);
                item.shrink(debit);
                needed -= debit;
            }
        }
        if needed > 0 {
            return Err(ExchangeOutcome::InsufficientItems);
        }
        for (slot, _, item) in replacements {
            staged.set_item(slot, item);
        }
        if !staged.add(&mut reward) {
            return Err(ExchangeOutcome::InventoryFull);
        }
        Ok(())
    });
    Ok(match result {
        Ok(()) => ExchangeOutcome::Completed,
        Err(outcome) => outcome,
    })
}

#[cfg(test)]
mod tests {
    use steel_registry::{init_vanilla_registry, vanilla_items};

    use super::*;

    #[test]
    fn full_inventory_is_unchanged_unless_the_complete_purchase_fits() {
        init_vanilla_registry();
        let mut inventory = PlayerInventory::new();
        for slot in 0..PlayerInventory::INVENTORY_SIZE {
            inventory.set_item(slot, ItemStack::with_count(&vanilla_items::STONE, 64));
        }
        let price = ItemStack::with_count(&vanilla_items::IRON_INGOT, 4);
        let reward = ItemStack::with_count(&vanilla_items::WHITE_WOOL, 16);
        for (in_slot, expected) in [
            (3, ExchangeOutcome::InsufficientItems),
            (5, ExchangeOutcome::InventoryFull),
        ] {
            inventory.set_item(0, price.copy_with_count(in_slot));
            assert_eq!(
                exchange(&mut inventory, &price, reward.clone(), vec![]),
                Ok(expected)
            );
            assert_eq!(inventory.get_item(0).count(), in_slot);
        }
        inventory.set_item(0, price.copy_with_count(3));
        inventory.set_offhand_item(price.copy_with_count(2));
        assert_eq!(
            exchange(&mut inventory, &price, reward.clone(), vec![]),
            Ok(ExchangeOutcome::Completed)
        );
        assert_eq!(inventory.get_item(0), &reward);
        assert_eq!(inventory.get_offhand_item().count(), 1);
    }

    #[test]
    fn replacements_cannot_restore_payment_or_overwrite_unobserved_components() {
        init_vanilla_registry();
        let mut inventory = PlayerInventory::new();
        let price = ItemStack::with_count(&vanilla_items::IRON_INGOT, 4);
        inventory.set_item(0, price.clone());
        assert!(
            exchange(
                &mut inventory,
                &price,
                ItemStack::empty(),
                vec![(0, price.clone(), price.clone())]
            )
            .is_err()
        );
        let old = ItemStack::new(&vanilla_items::IRON_PICKAXE);
        let mut changed = old.clone();
        changed.set_damage_value(7);
        assert_eq!(to_spec(&old), to_spec(&changed));
        inventory.set_item(1, changed.clone());
        assert!(
            exchange(
                &mut inventory,
                &price,
                ItemStack::empty(),
                vec![(1, old, ItemStack::empty())]
            )
            .is_err()
        );
        assert_eq!(inventory.get_item(0), &price);
        assert_eq!(inventory.get_item(1), &changed);
    }
}
