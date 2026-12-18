use super::*;

#[test]
fn armor_audience_filters_first_pairing_and_deltas_until_visibility_is_restored() {
    init_vanilla_registry();
    let tracker = EntityTracker::new();
    let wearer = PairingTestEntity::new(1, Vec::new());
    let armor = EquipmentSlotItem {
        slot: EquipmentSlot::Chest,
        item_stack: ItemStack::new(&vanilla_items::ELYTRA),
    };
    let hand = EquipmentSlotItem {
        slot: EquipmentSlot::MainHand,
        item_stack: ItemStack::new(&vanilla_items::IRON_SWORD),
    };
    wearer.set_equipment(vec![armor.clone(), hand.clone()]);
    let wearer: SharedEntity = wearer;
    let friend = uuid::Uuid::from_u128(10);
    let opponent = uuid::Uuid::from_u128(11);
    track_entity_for_player(&tracker, &wearer, 2);

    assert!(tracker.set_armor_audience(
        wearer.id(),
        Some([friend].into()),
        |before, after, seen| {
            assert!(seen.contains(&2));
            assert!(before.shows_armor(opponent));
            assert!(!after.shows_armor(opponent));
        }
    ));
    let paired_slots = |viewer_id, viewer| {
        let mut slots = Vec::new();
        tracker.with_spawn_pairing(&wearer, viewer_id, viewer, |pairing| {
            slots = pairing
                .equipment
                .into_iter()
                .map(|entry| entry.slot)
                .collect();
        });
        slots
    };
    assert_eq!(
        paired_slots(2, friend),
        [EquipmentSlot::Chest, EquipmentSlot::MainHand]
    );
    mark_seen_by_player(&tracker, wearer.id(), 3);
    assert_eq!(paired_slots(3, opponent), [EquipmentSlot::MainHand]);
    tracker.with_equipment_audience(wearer.id(), |audience, _| {
        let delta = audience
            .hidden_delta(&[armor.clone(), hand.clone()])
            .unwrap();
        assert_eq!(delta.len(), 1);
        assert_eq!(delta[0].item_stack, hand.item_stack);
        assert!(
            audience
                .hidden_delta(std::slice::from_ref(&armor))
                .unwrap()
                .is_empty()
        );
        assert!(audience.hidden_delta(std::slice::from_ref(&hand)).is_none());
    });

    assert!(
        tracker.set_armor_audience(wearer.id(), None, |before, after, seen| {
            assert!(seen.contains(&3));
            assert!(!before.shows_armor(opponent));
            assert!(after.shows_armor(opponent));
        })
    );
    assert_eq!(
        paired_slots(3, opponent),
        [EquipmentSlot::Chest, EquipmentSlot::MainHand]
    );
}

#[test]
fn spawn_pairing_includes_syncable_attributes() {
    init_vanilla_registry();

    let entity = PairingTestEntity::shared(vec![AttributeSnapshot {
        attribute_id: 7,
        base_value: 1.25,
        modifiers: Vec::new(),
    }]);
    let pairing = EntitySpawnPairing::from_entity(&entity, Vec::new());

    assert_eq!(pairing.spawn_packet.id, entity.id());
    assert_eq!(pairing.attributes.len(), 1);
    assert_eq!(pairing.attributes[0].attribute_id, 7);
    assert_eq!(
        pairing.attributes[0].base_value.to_bits(),
        1.25_f64.to_bits()
    );
}

#[test]
fn spawn_pairing_includes_non_empty_equipment() {
    init_vanilla_registry();

    let entity_typed = PairingTestEntity::new(1, Vec::new());
    let stack = ItemStack::new(&vanilla_items::ELYTRA);
    entity_typed.set_equipment(vec![EquipmentSlotItem {
        slot: EquipmentSlot::Chest,
        item_stack: stack.clone(),
    }]);
    let entity: SharedEntity = entity_typed;
    let pairing = EntitySpawnPairing::from_entity(&entity, Vec::new());

    assert_eq!(pairing.spawn_packet.id, entity.id());
    assert_eq!(pairing.equipment.len(), 1);
    assert_eq!(pairing.equipment[0].slot, EquipmentSlot::Chest);
    assert_eq!(pairing.equipment[0].item_stack, stack);
}

#[test]
fn spawn_pairing_uses_entity_spawn_packet_position() {
    init_vanilla_registry();

    let entity: SharedEntity = LeashFenceKnotEntity::new_attached(
        &vanilla_entities::LEASH_KNOT,
        1,
        BlockPos::new(4, 65, -9),
        Weak::new(),
    );
    let pairing = EntitySpawnPairing::from_entity(&entity, Vec::new());

    assert_eq!(pairing.spawn_packet.position.x.to_bits(), 4.0_f64.to_bits());
    assert_eq!(
        pairing.spawn_packet.position.y.to_bits(),
        65.0_f64.to_bits()
    );
    assert_eq!(
        pairing.spawn_packet.position.z.to_bits(),
        (-9.0_f64).to_bits()
    );
}
