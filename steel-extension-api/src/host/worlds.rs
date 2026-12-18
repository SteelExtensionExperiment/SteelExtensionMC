//! Host side of world visits, time, weather, item drops, entities and extension messaging.
use std::sync::Arc;

use glam::DVec3;

use steel_core::{
    entity::{Entity, RemovalReason, next_entity_id},
    inventory::container::Container,
    server::Server as CoreServer,
    world::{MAX_WORLD_BORDER_SIZE, MIN_WORLD_BORDER_SIZE, World as CoreWorld},
};
use steel_protocol::packets::{
    common::CCustomPayload,
    game::{CAddEntity, SoundSource},
};
use steel_registry::{REGISTRY, RegistryEntry, sound_events, vanilla_entities};
use steel_utils::Identifier;

use super::{items::to_stack, players::find};
use crate::{PlayerId, Position, World, items::ItemSpec, worlds::Weather};

/// Vanilla `LightningBolt` thunder is heard from 10 000 blocks; the impact from nearby.
const THUNDER_VOLUME: f32 = 10_000.0;
/// Vanilla `ServerLevel` lightning visibility for the add-entity packet.
const LIGHTNING_VIEW_DISTANCE_SQ: f64 = 512.0 * 512.0;

fn key(text: &str) -> Result<Identifier, String> {
    text.parse().map_err(|error: &str| error.to_owned())
}

const fn dvec(position: Position) -> DVec3 {
    DVec3::new(position.x, position.y, position.z)
}

pub(crate) fn visit_world(
    server: &CoreServer,
    name: &str,
    callback: extern "C" fn(World<'_>, u64),
    token: u64,
) -> Result<(), String> {
    let world = server
        .worlds
        .get(&key(name)?)
        .ok_or_else(|| format!("world {name} is not loaded"))?;
    callback(World::from_host(&world), token);
    Ok(())
}

pub(crate) fn request_block_chunks(
    world: &CoreWorld,
    positions: &[crate::BlockPos],
) -> Result<crate::worlds::ChunkLease, String> {
    use steel_core::chunk::{
        chunk_request::{ChunkRequest, ChunkTicketKind},
        status::ChunkStatus,
    };
    use steel_utils::{BlockPos, ChunkPos};

    let chunks = positions
        .iter()
        .map(|pos| {
            let block = BlockPos::new(pos.x, pos.y, pos.z);
            if !world.is_in_valid_bounds(block) {
                return Err("block position is outside world bounds".to_owned());
            }
            Ok(ChunkPos::from_block_pos(block))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let request = world.chunk_map.request_chunks(ChunkRequest {
        positions: chunks,
        status: ChunkStatus::Full,
        ticket_kind: ChunkTicketKind::Extension,
    });
    Ok(crate::worlds::ChunkLease::from_request(request))
}

pub(crate) fn send_plugin_message(
    server: &CoreServer,
    id: PlayerId,
    channel: &str,
    data: &[u8],
) -> Result<(), String> {
    let channel = key(channel)?;
    if channel.namespace == "minecraft" {
        return Err("extension channels must not use the minecraft namespace".into());
    }
    find(server, id)?.send_packet(CCustomPayload::new(channel, data.into()));
    Ok(())
}

pub(crate) fn day_time(world: &CoreWorld) -> i64 {
    world
        .dimension_type
        .default_clock
        .and_then(|clock| world.clock_total_ticks(clock))
        .unwrap_or(0)
}

pub(crate) fn set_day_time(world: &CoreWorld, ticks: i64) -> Result<(), String> {
    let clock = world
        .dimension_type
        .default_clock
        .ok_or("this dimension has no day clock")?;
    world
        .set_clock_total_ticks(clock, ticks)
        .ok_or_else(|| "this world does not track its day clock".to_owned())
}

pub(crate) fn set_world_border_size(
    world: &CoreWorld,
    size: f64,
    ticks: i64,
) -> Result<(), String> {
    if !(MIN_WORLD_BORDER_SIZE..=MAX_WORLD_BORDER_SIZE).contains(&size) {
        return Err(format!(
            "world border size must be from {MIN_WORLD_BORDER_SIZE} to {MAX_WORLD_BORDER_SIZE}"
        ));
    }
    let moved = if ticks > 0 {
        world.lerp_world_border_size_between(world.world_border_size(), size, ticks)
    } else {
        world.set_world_border_size(size)
    };
    moved.map_err(|error| error.to_string())
}

pub(crate) fn weather(world: &CoreWorld) -> Weather {
    let level_data = world.level_data.read();
    match (level_data.is_raining(), level_data.is_thundering()) {
        (_, true) => Weather::Thunder,
        (true, false) => Weather::Rain,
        (false, false) => Weather::Clear,
    }
}

pub(crate) fn set_weather(
    world: &CoreWorld,
    weather: Weather,
    duration: i32,
) -> Result<(), String> {
    if duration <= 0 {
        return Err("weather duration must be positive".into());
    }
    // Same parameter sets as `/weather`.
    let (clear_time, rain_time, raining, thundering) = match weather {
        Weather::Clear => (duration, 0, false, false),
        Weather::Rain => (0, duration, true, false),
        Weather::Thunder => (0, duration, true, true),
    };
    world.set_weather_parameters(clear_time, rain_time, raining, thundering);
    Ok(())
}

pub(crate) fn take_ender_chest(
    server: &CoreServer,
    id: PlayerId,
) -> Result<Vec<steel_registry::item_stack::ItemStack>, String> {
    let player = find(server, id)?;
    let items = {
        let mut chest = player.ender_chest_inventory.lock();
        let items = (0..chest.get_container_size())
            .map(|slot| chest.remove_item_no_update(slot))
            .filter(|item| !item.is_empty())
            .collect();
        chest.set_changed();
        items
    };
    player.broadcast_inventory_changes();
    Ok(items)
}

pub(crate) fn insert_stack(
    server: &CoreServer,
    id: PlayerId,
    item: &steel_registry::item_stack::ItemStack,
) -> Result<steel_registry::item_stack::ItemStack, String> {
    let player = find(server, id)?;
    let mut remaining = item.copy_with_count(item.count());
    player.inventory.lock().add(&mut remaining);
    player.broadcast_inventory_changes();
    Ok(remaining)
}

pub(crate) fn drop_ender_chest(
    world: &Arc<CoreWorld>,
    id: PlayerId,
    position: Position,
) -> Result<(), String> {
    let owner = world
        .players
        .get_by_uuid(&uuid::Uuid::from_bytes(id.bytes))
        .filter(|player| player.id() == id.entity_id && !player.is_removed())
        .ok_or("ender chest owner is no longer in this world")?;
    let result = world.drop_container_contents(&owner.ender_chest_inventory, dvec(position));
    owner.broadcast_inventory_changes();
    result
}

pub(crate) fn drop_stack(
    world: &Arc<CoreWorld>,
    position: Position,
    stack: steel_registry::item_stack::ItemStack,
) -> Result<i32, String> {
    let pos = dvec(position);
    if !pos.is_finite() {
        return Err("item position must be finite".into());
    }
    world
        .try_spawn_item(pos, stack)
        .map_err(|error| error.to_string())?
        .map(|entity| entity.id())
        .ok_or_else(|| "cannot drop an empty stack".into())
}

pub(crate) fn drop_item(
    world: &Arc<CoreWorld>,
    position: Position,
    item: &ItemSpec,
) -> Result<i32, String> {
    let stack = to_stack(&REGISTRY, item)?;
    if stack.is_empty() {
        return Err("cannot drop an empty stack".into());
    }
    drop_stack(world, position, stack)
}

pub(crate) fn count_dropped_items(
    world: &CoreWorld,
    center: Position,
    radius: f64,
    item: &str,
) -> Result<u32, String> {
    use steel_core::entity::entities::ItemEntity;
    use steel_registry::{REGISTRY, RegistryExt as _};
    use steel_utils::{Downcast as _, WorldAabb};

    const MAX_QUERY_RADIUS: f64 = 128.0;
    let center = dvec(center);
    if !center.is_finite() || !(0.0..=MAX_QUERY_RADIUS).contains(&radius) {
        return Err("item query needs a finite center and radius in 0–128".into());
    }
    let item = REGISTRY
        .items
        .by_key(&key(item)?)
        .ok_or_else(|| format!("unknown item {item}"))?;
    let min = center - DVec3::splat(radius);
    let max = center + DVec3::splat(radius);
    let bounds = WorldAabb::new(min.x, min.y, min.z, max.x, max.y, max.z);
    let drops = world.get_entities_in_aabb_matching(&bounds, |entity| {
        !entity.is_removed() && entity.entity_type() == &vanilla_entities::ITEM
    });
    let count = drops
        .iter()
        .filter_map(|entity| {
            let stack = entity.as_ref().downcast_ref::<ItemEntity>()?.item();
            stack.is(item).then(|| stack.count().cast_unsigned())
        })
        .fold(0u32, u32::saturating_add);
    Ok(count)
}

pub(crate) fn drop_item_with_velocity(
    world: &Arc<CoreWorld>,
    position: Position,
    item: &ItemSpec,
    velocity: Position,
) -> Result<i32, String> {
    let (position, velocity) = (dvec(position), dvec(velocity));
    if !position.is_finite() || !velocity.is_finite() {
        return Err("item position and velocity must be finite".into());
    }
    let stack = to_stack(&REGISTRY, item)?;
    world
        .spawn_item_with_velocity(position, stack, velocity)
        .map(|entity| entity.id())
        .ok_or_else(|| "could not spawn the dropped item".into())
}

pub(crate) fn remove_entity(world: &CoreWorld, entity_id: i32) -> Result<bool, String> {
    let Some(entity) = world.get_entity_by_id(entity_id) else {
        return Ok(false);
    };
    if entity.entity_type() == &vanilla_entities::PLAYER {
        return Err("players cannot be removed; kick or kill them instead".into());
    }
    entity.set_removed(RemovalReason::Discarded);
    Ok(true)
}

/// Mirrors Paper's `strikeLightningEffect`: a visual bolt the client removes by itself after
/// its flashes, with vanilla's thunder and impact sounds, but no fire or damage.
pub(crate) fn strike_lightning_effect(world: &CoreWorld, position: Position) -> i32 {
    let pos = dvec(position);
    #[expect(
        clippy::cast_possible_wrap,
        clippy::cast_possible_truncation,
        reason = "entity type ids are small registry indices"
    )]
    let packet = CAddEntity {
        id: next_entity_id(),
        uuid: uuid::Uuid::new_v4(),
        entity_type: vanilla_entities::LIGHTNING_BOLT.id() as i32,
        position: pos,
        velocity: DVec3::ZERO,
        x_rot: 0,
        y_rot: 0,
        head_y_rot: 0,
        data: 0,
    };
    let mut sent = 0;
    world.players.iter_players(|_, player| {
        if player.position().distance_squared(pos) < LIGHTNING_VIEW_DISTANCE_SQ {
            player.send_packet(packet.clone());
            sent += 1;
        }
        true
    });
    let pitch = || 0.8 + rand::random::<f32>() * 0.2;
    world.play_sound_at(
        &sound_events::ENTITY_LIGHTNING_BOLT_THUNDER,
        SoundSource::Weather,
        pos,
        THUNDER_VOLUME,
        pitch(),
        None,
    );
    world.play_sound_at(
        &sound_events::ENTITY_LIGHTNING_BOLT_IMPACT,
        SoundSource::Weather,
        pos,
        2.0,
        0.5 + rand::random::<f32>() * 0.2,
        None,
    );
    sent
}
