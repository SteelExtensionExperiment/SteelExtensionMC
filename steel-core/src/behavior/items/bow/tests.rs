use std::sync::Arc;

use steel_registry::data_components::vanilla_components::INTANGIBLE_PROJECTILE;
use steel_registry::item_stack::ItemStack;
use steel_registry::vanilla_items;
use steel_utils::Identifier;
use steel_utils::types::GameType;

use super::{BowItem, MIN_POWER, ProjectileWeaponItem, get_power_for_time};
use crate::behavior::init_behaviors;
use crate::inventory::container::Container;
use crate::player::Player;
use crate::player::player_inventory::PlayerInventory;
use crate::test_support::{TestPlayerBuilder, fresh_test_world};

fn draw(bow: &ItemStack, player: &Player) -> Option<Vec<ItemStack>> {
    let (projectile, slot) = player.get_ammo(bow)?;
    Some(BowItem.draw(bow, &projectile, slot, player))
}

#[test]
fn draw_starts_after_two_ticks_and_caps_at_twenty() {
    assert!(get_power_for_time(2) < MIN_POWER);
    assert!(get_power_for_time(3) >= MIN_POWER);
    assert!(get_power_for_time(19) < 1.0);
    assert!(get_power_for_time(20) >= 1.0);
    assert_eq!(get_power_for_time(80).to_bits(), 1.0_f32.to_bits());
}

#[test]
fn infinity_requires_ammo_and_only_preserves_ordinary_arrows() {
    steel_registry::init_vanilla_registry();
    init_behaviors();
    let fixture = fresh_test_world("bow_priority_infinity");
    let player = TestPlayerBuilder::new(Arc::clone(&fixture.world), "Archer", 10).build();
    let mut bow = ItemStack::new(&vanilla_items::BOW);
    bow.set_enchantments(&[(Identifier::vanilla_static("infinity"), 1)], false);
    assert!(draw(&bow, &player).is_none());
    {
        let mut inventory = player.inventory.lock();
        inventory.set_selected_slot(4);
        inventory.set_item(0, ItemStack::new(&vanilla_items::ARROW));
        inventory.set_selected_item(ItemStack::new(&vanilla_items::TIPPED_ARROW));
        inventory.set_item(
            PlayerInventory::SLOT_OFFHAND,
            ItemStack::new(&vanilla_items::SPECTRAL_ARROW),
        );
    }
    for expected in [
        &*vanilla_items::SPECTRAL_ARROW,
        &*vanilla_items::TIPPED_ARROW,
    ] {
        let drawn = draw(&bow, &player).expect("held ammunition");
        assert_eq!(drawn.len(), 1);
        assert_eq!(drawn[0].item(), expected);
        assert!(drawn[0].get(INTANGIBLE_PROJECTILE).is_none());
    }
    let drawn = draw(&bow, &player).expect("inventory ammunition");
    assert_eq!(drawn[0].item(), &*vanilla_items::ARROW);
    assert!(drawn[0].get(INTANGIBLE_PROJECTILE).is_some());
    assert_eq!(player.inventory.lock().get_item(0).count(), 1);
}

#[test]
fn multishot_spends_only_one_arrow_and_creative_can_draw_without_ammunition() {
    steel_registry::init_vanilla_registry();
    init_behaviors();
    let fixture = fresh_test_world("bow_multishot_creative");
    let player = TestPlayerBuilder::new(Arc::clone(&fixture.world), "Archer", 10).build();
    let mut bow = ItemStack::new(&vanilla_items::BOW);
    bow.set_enchantments(&[(Identifier::vanilla_static("multishot"), 1)], false);
    player
        .inventory
        .lock()
        .set_item(3, ItemStack::new(&vanilla_items::SPECTRAL_ARROW));
    let arrows = draw(&bow, &player).expect("spectral arrows");
    assert_eq!(arrows.len(), 3);
    assert!(
        arrows
            .iter()
            .all(|stack| stack.item() == &*vanilla_items::SPECTRAL_ARROW && stack.count() == 1)
    );
    assert!(arrows[0].get(INTANGIBLE_PROJECTILE).is_none());
    assert!(
        arrows[1..]
            .iter()
            .all(|stack| stack.get(INTANGIBLE_PROJECTILE).is_some())
    );
    assert!(player.inventory.lock().get_item(3).is_empty());

    player.restore_game_modes(GameType::Creative, None);
    player
        .abilities
        .lock()
        .update_for_game_mode(GameType::Creative);
    let arrows = draw(&bow, &player).expect("virtual creative arrows");
    assert_eq!(arrows.len(), 3);
    assert!(
        arrows
            .iter()
            .all(|stack| stack.item() == &*vanilla_items::ARROW
                && stack.get(INTANGIBLE_PROJECTILE).is_some())
    );
    assert!(player.inventory.lock().is_empty());
}
