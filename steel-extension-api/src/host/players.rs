//! Host implementations of player bindings.
use std::sync::Arc;

use glam::DVec3;
use stabby::{string::String as ApiString, vec::Vec as ApiVec};

use steel_core::{
    entity::{Entity, prelude::*},
    extension::events::TeleportCause,
    inventory::container::Container,
    permission::{PermissionExpr, PermissionKey, PermissionMetadataValue, PermissionState},
    player::connection::NetworkConnection,
    player::{Player, player_inventory::Prediction},
    server::Server as CoreServer,
};
use steel_registry::{
    REGISTRY, RegistryExt, data_components::vanilla_components::CUSTOM_NAME, item_stack::ItemStack,
};
use steel_utils::{Identifier, types::GameType};

use super::events::{parse_text, player_id};
use crate::{
    ApiResult, GameMode, PlayerId,
    events::Location,
    players::{
        CombatProfile, CombatStyle, KnockbackConfig, MetadataKind, MetadataValue, PermissionValue,
    },
};

pub(crate) fn set_armor_viewers(
    server: &CoreServer,
    id: PlayerId,
    viewers: Option<&[crate::players::Uuid]>,
) -> Result<(), String> {
    let player = find(server, id)?;
    let viewers = viewers.map(|ids| {
        ids.iter()
            .map(|id| uuid::Uuid::from_bytes(id.bytes))
            .collect()
    });
    if player.get_world().set_armor_viewers(&player, viewers) {
        Ok(())
    } else {
        Err("player is no longer tracked in this world".into())
    }
}

/// Finds the online player with this exact session identity.
pub(crate) fn find(server: &CoreServer, id: PlayerId) -> Result<Arc<Player>, String> {
    server
        .get_players()
        .into_iter()
        .find(|p| {
            p.gameprofile.id().as_bytes() == &id.bytes
                && p.id() == id.entity_id
                && !p.connection.closed()
        })
        .ok_or_else(|| "player is no longer connected".into())
}

/// Runs `read` on a connected player.
pub(crate) fn with_player<T>(
    server: &CoreServer,
    id: PlayerId,
    read: impl FnOnce(&Arc<Player>) -> T,
) -> Result<T, String> {
    find(server, id).map(|player| read(&player))
}

pub(crate) fn by_name(server: &CoreServer, name: &str) -> Option<PlayerId> {
    server
        .get_players()
        .into_iter()
        .find(|p| !p.connection.closed() && p.gameprofile.name().eq_ignore_ascii_case(name))
        .map(|p| player_id(&p))
}

pub(crate) fn by_uuid(server: &CoreServer, uuid: [u8; 16]) -> Option<PlayerId> {
    server
        .get_players()
        .into_iter()
        .find(|p| !p.connection.closed() && p.gameprofile.id().as_bytes() == &uuid)
        .map(|p| player_id(&p))
}

pub(crate) fn teleport_to(
    server: &CoreServer,
    id: PlayerId,
    destination: &Location,
) -> Result<(), String> {
    let player = find(server, id)?;
    let key: Identifier = destination.world.as_str().parse().map_err(str::to_owned)?;
    let world = server.worlds.get(&key).ok_or("world is not loaded")?;
    if world.domain() != player.get_world().domain() {
        return Err("teleport destinations must stay in the player's domain".into());
    }
    let position = DVec3::new(destination.x, destination.y, destination.z);
    if !position.is_finite() || !destination.yaw.is_finite() || !destination.pitch.is_finite() {
        return Err("teleport destination must be finite".into());
    }
    if !player.teleport_to(
        &world,
        position,
        (destination.yaw, destination.pitch),
        &TeleportCause::PLUGIN,
    ) {
        return Err("teleport was cancelled or could not be applied".into());
    }
    Ok(())
}

pub(crate) fn world_keys(server: &CoreServer) -> ApiVec<ApiString> {
    server
        .worlds
        .values()
        .map(|world| world.key.to_string().into())
        .collect()
}

pub(crate) fn health(server: &CoreServer, id: PlayerId) -> ApiResult<f32> {
    with_player(server, id, |p| p.living().health())
        .map_err(ApiString::from)
        .into()
}

pub(crate) fn max_health(server: &CoreServer, id: PlayerId) -> ApiResult<f32> {
    with_player(server, id, |p| p.living().max_health())
        .map_err(ApiString::from)
        .into()
}

pub(crate) fn set_health(server: &CoreServer, id: PlayerId, health: f32) -> Result<(), String> {
    if !health.is_finite() {
        return Err("health must be finite".into());
    }
    find(server, id)?.living().set_health(health);
    Ok(())
}

fn core_to_api_combat_profile(profile: steel_core::combat::CombatProfile) -> CombatProfile {
    CombatProfile {
        knockback: KnockbackConfig {
            friction: profile.knockback.friction,
            horizontal: profile.knockback.horizontal,
            vertical: profile.knockback.vertical,
            vertical_limit: profile.knockback.vertical_limit,
            extra_horizontal: profile.knockback.extra_horizontal,
            extra_vertical: profile.knockback.extra_vertical,
            velocity_inheritance: profile.knockback.velocity_inheritance,
            attacker_slowdown_factor: profile.knockback.attacker_slowdown_factor,
            air_vertical_kb: profile.knockback.air_vertical_kb,
            sync_attacker_slowdown: profile.knockback.sync_attacker_slowdown,
            require_sprint_reset: profile.knockback.require_sprint_reset,
        },
        max_no_damage_ticks: profile.max_no_damage_ticks,
        style: match profile.style {
            steel_core::combat::CombatStyle::Modern => CombatStyle::Modern,
            steel_core::combat::CombatStyle::Classic => CombatStyle::Classic,
        },
        disable_collision: profile.disable_collision,
        auto_sword_blocking: profile.auto_sword_blocking,
        classic_hitbox_margin: profile.classic_hitbox_margin,
        legacy_regen: profile.legacy_regen,
        legacy_combat_damage: profile.legacy_combat_damage,
    }
}

fn api_to_core_combat_profile(
    profile: CombatProfile,
) -> Result<steel_core::combat::CombatProfile, String> {
    let kb = profile.knockback;
    if !kb.friction.is_finite()
        || kb.friction <= 0.0
        || !kb.horizontal.is_finite()
        || !kb.vertical.is_finite()
        || !kb.vertical_limit.is_finite()
        || !kb.extra_horizontal.is_finite()
        || !kb.extra_vertical.is_finite()
        || !kb.velocity_inheritance.is_finite()
        || !kb.attacker_slowdown_factor.is_finite()
    {
        return Err("knockback values must be finite and friction must be positive".into());
    }
    if profile.max_no_damage_ticks < 0 {
        return Err("max_no_damage_ticks must be non-negative".into());
    }
    Ok(steel_core::combat::CombatProfile {
        style: match profile.style {
            CombatStyle::Modern => steel_core::combat::CombatStyle::Modern,
            CombatStyle::Classic => steel_core::combat::CombatStyle::Classic,
        },
        knockback: steel_core::combat::KnockbackConfig {
            friction: kb.friction,
            horizontal: kb.horizontal,
            vertical: kb.vertical,
            vertical_limit: kb.vertical_limit,
            extra_horizontal: kb.extra_horizontal,
            extra_vertical: kb.extra_vertical,
            air_vertical_kb: kb.air_vertical_kb,
            velocity_inheritance: kb.velocity_inheritance,
            attacker_slowdown_factor: kb.attacker_slowdown_factor,
            sync_attacker_slowdown: kb.sync_attacker_slowdown,
            require_sprint_reset: kb.require_sprint_reset,
        },
        max_no_damage_ticks: profile.max_no_damage_ticks,
        disable_collision: profile.disable_collision,
        auto_sword_blocking: profile.auto_sword_blocking,
        classic_hitbox_margin: profile.classic_hitbox_margin,
        legacy_regen: profile.legacy_regen,
        legacy_combat_damage: profile.legacy_combat_damage,
    })
}

pub(crate) fn combat_profile(server: &CoreServer, id: PlayerId) -> Result<CombatProfile, String> {
    with_player(server, id, |p| {
        core_to_api_combat_profile(p.combat_profile())
    })
}

pub(crate) fn set_combat_profile(
    server: &CoreServer,
    id: PlayerId,
    profile: CombatProfile,
) -> Result<(), String> {
    let core_profile = api_to_core_combat_profile(profile)?;
    find(server, id)?.set_combat_profile(core_profile);
    Ok(())
}

pub(crate) fn reset_combat_profile(server: &CoreServer, id: PlayerId) -> Result<(), String> {
    find(server, id)?.reset_combat_profile();
    Ok(())
}

pub(crate) fn set_food(
    server: &CoreServer,
    id: PlayerId,
    food: i32,
    saturation: f32,
) -> Result<(), String> {
    if !saturation.is_finite() {
        return Err("saturation must be finite".into());
    }
    let player = find(server, id)?;
    let mut data = player.food_data.lock();
    data.food_level = food.clamp(0, 20);
    #[expect(
        clippy::cast_precision_loss,
        reason = "food levels are at most 20, exactly representable"
    )]
    let limit = data.food_level as f32;
    data.saturation_level = saturation.clamp(0.0, limit);
    Ok(())
}

pub(crate) fn game_mode(server: &CoreServer, id: PlayerId) -> ApiResult<GameMode> {
    with_player(server, id, |p| match p.game_mode() {
        GameType::Creative => GameMode::Creative,
        GameType::Adventure => GameMode::Adventure,
        GameType::Spectator => GameMode::Spectator,
        GameType::Survival => GameMode::Survival,
    })
    .map_err(ApiString::from)
    .into()
}

pub(crate) fn set_allow_flight(
    server: &CoreServer,
    id: PlayerId,
    allow: bool,
) -> Result<(), String> {
    let player = find(server, id)?;
    {
        let mut abilities = player.abilities.lock();
        abilities.may_fly = allow;
        if !allow {
            abilities.flying = false;
        }
    }
    player.send_abilities();
    Ok(())
}

pub(crate) fn kick(server: &CoreServer, id: PlayerId, reason: &str) -> Result<(), String> {
    find(server, id)?.disconnect(parse_text(reason));
    Ok(())
}

pub(crate) fn send_message(server: &CoreServer, id: PlayerId, text: &str) -> Result<(), String> {
    find(server, id)?.send_message(&parse_text(text));
    Ok(())
}

pub(crate) fn send_action_bar(server: &CoreServer, id: PlayerId, text: &str) -> Result<(), String> {
    find(server, id)?.send_action_bar(parse_text(text));
    Ok(())
}

pub(crate) fn send_title(
    server: &CoreServer,
    id: PlayerId,
    title: &str,
    subtitle: &str,
    (fade_in, stay, fade_out): (i32, i32, i32),
) -> Result<(), String> {
    let player = find(server, id)?;
    player.send_title_times(fade_in, stay, fade_out);
    if !subtitle.is_empty() {
        player.send_subtitle(parse_text(subtitle));
    }
    player.send_title(parse_text(title));
    Ok(())
}

pub(crate) fn broadcast(server: &CoreServer, text: &str) {
    server.broadcast_system_chat(&parse_text(text), None);
}

pub(crate) fn permission(
    server: &CoreServer,
    id: PlayerId,
    node: &str,
) -> Result<PermissionValue, String> {
    let key = PermissionKey::parse(node).map_err(|error| error.to_string())?;
    let player = find(server, id)?;
    Ok(match player.permission_state(&PermissionExpr::key(key)) {
        Some(PermissionState::Allow) => PermissionValue::Allow,
        Some(PermissionState::Deny) => PermissionValue::Deny,
        None => PermissionValue::Unset,
    })
}

pub(crate) fn permission_metadata(
    server: &CoreServer,
    id: PlayerId,
    key: &str,
) -> Result<Option<MetadataValue>, String> {
    let key: Identifier = key.parse().map_err(str::to_owned)?;
    let player = find(server, id)?;
    Ok(player.permission_metadata(&key).map(|value| {
        let text = value.to_string().into();
        match value {
            PermissionMetadataValue::Bool(boolean) => MetadataValue {
                kind: MetadataKind::Bool,
                text,
                integer: 0,
                boolean,
            },
            PermissionMetadataValue::Integer(integer) => MetadataValue {
                kind: MetadataKind::Integer,
                text,
                integer,
                boolean: false,
            },
            PermissionMetadataValue::String(_) => MetadataValue {
                kind: MetadataKind::String,
                text,
                integer: 0,
                boolean: false,
            },
        }
    }))
}

pub(crate) fn give_item(
    server: &CoreServer,
    id: PlayerId,
    item: &str,
    count: i32,
    name: &str,
) -> Result<i32, String> {
    if count <= 0 {
        return Err("item count must be positive".into());
    }
    let key: Identifier = item.parse().map_err(str::to_owned)?;
    let item = REGISTRY
        .items
        .by_key(&key)
        .ok_or_else(|| format!("unknown item {key}"))?;
    let player = find(server, id)?;
    let max_stack = ItemStack::new(item).max_stack_size().max(1);
    let mut remaining = count;
    let mut dropped = 0;
    while remaining > 0 {
        let size = remaining.min(max_stack);
        remaining -= size;
        let mut stack = ItemStack::with_count(item, size);
        if !name.is_empty() {
            stack.set(CUSTOM_NAME, parse_text(name));
        }
        let added = player.inventory.lock().add(&mut stack);
        if !added || !stack.is_empty() {
            dropped += stack.count();
            let _ = player.drop_item(stack, false, Prediction::ServerOnly);
        }
    }
    player.broadcast_inventory_changes();
    Ok(dropped)
}
