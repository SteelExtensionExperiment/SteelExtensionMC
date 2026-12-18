use steel_registry::{
    REGISTRY, RegistryExt, TaggedRegistryExt, biome::BiomeRef, equipment::EquipmentSlot,
    item_stack::ItemStack,
};
use steel_utils::{BlockPos, ChunkPos, Identifier, random::Random};

use super::{DamageSourceInfo, EntityRef, LootContext, OperationResult};
use crate::{entity::Entity, world::World};

pub(super) fn location_biome(world: &World, pos: BlockPos) -> Option<BiomeRef> {
    if !world.is_in_valid_bounds(pos) || !world.chunk_map.has_chunk(ChunkPos::from_block_pos(pos)) {
        return None;
    }
    world.biome_at(pos)
}

pub(super) fn damage_has_tag(source: DamageSourceInfo<'_>, tag: &Identifier) -> bool {
    if let Some(kind) = source
        .damage_type
        .and_then(|key| REGISTRY.damage_types.by_key(key))
    {
        return REGISTRY.damage_types.is_in_tag(kind, tag);
    }
    source.tags.contains(tag)
}

pub(super) fn item_enchantment_matches(
    item: &ItemStack,
    key: &Identifier,
    tag: bool,
    min: i32,
    max: i32,
) -> bool {
    let matches_level = |level| level > 0 && (min..=max).contains(&level);
    if !tag {
        return matches_level(item.get_enchantment_level(key));
    }

    item.get_enchantments().is_some_and(|enchantments| {
        enchantments.iter().any(|(key_id, level)| {
            matches_level(*level as i32)
                && REGISTRY
                    .enchantments
                    .by_key(key_id)
                    .is_some_and(|enchantment| REGISTRY.enchantments.is_in_tag(enchantment, key))
        })
    })
}

pub(super) fn equipment_matches(
    entity: EntityRef<'_>,
    slot: EquipmentSlot,
    predicate: impl Fn(&ItemStack) -> bool,
) -> bool {
    if let Some(equipment) = entity.equipment {
        return predicate(equipment.get(slot));
    }
    let Some(living) = entity.entity.and_then(Entity::as_living_entity) else {
        return false;
    };
    let mut matches = false;
    living.with_equipment_slot(slot, &mut |item| matches = predicate(item));
    matches
}

/// Vanilla `LootItemRandomChanceCondition`.
pub(super) fn random_chance(random: &mut (dyn Random + Send), chance: f32) -> bool {
    random.next_f32() < chance
}

/// Vanilla `LocationCheck` with Steel's supported biome predicate. Without a
/// biome matcher only the origin's presence is checked, as vanilla does for an
/// absent or empty predicate.
pub(super) fn location_check(
    ctx: &LootContext<'_>,
    offset: [i32; 3],
    biome_matches: Option<&dyn Fn(BiomeRef) -> bool>,
) -> OperationResult<bool> {
    let Some(origin) = ctx.origin else {
        return Ok(false);
    };
    let Some(matches) = biome_matches else {
        return Ok(true);
    };
    let Some(world) = ctx.world else {
        return ctx.unsupported("minecraft:location_check requires a world");
    };
    let [x, y, z] = offset;
    let pos = BlockPos::containing(
        origin.x + f64::from(x),
        origin.y + f64::from(y),
        origin.z + f64::from(z),
    );
    Ok(location_biome(world, pos).is_some_and(matches))
}
