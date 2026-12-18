//! Knockback, blocking, and mixed-profile combat dispatch.

use std::borrow::Cow;

use glam::DVec3;
use steel_math::trig;
use steel_protocol::packets::game::CSetEntityMotion;
use steel_registry::data_components::BlocksAttacks;
use steel_registry::data_components::vanilla_components::{
    AttackRange, DamageReduction, ItemDamageFunction,
};
use steel_registry::{RegistryHolderSet, vanilla_entities};
use steel_utils::Identifier;

use crate::combat::{CombatProfile, CombatStyle, MixedCombatPolicy};
use crate::entity::{Entity, Living, prelude::*};
use crate::player::Player;

/// Attack-speed modifier added to `minecraft:attack_speed` in Classic mode so modern clients
/// hide the attack cooldown indicator and sword recharge animation.
pub const CLASSIC_ATTACK_SPEED_BONUS: f64 = 1020.0;
/// Vanilla 1.8.8 exhaustion added per melee attack (`EntityHuman.attack`).
pub const CLASSIC_ATTACK_EXHAUSTION: f32 = 0.3;
/// Vanilla 1.8.8 exhaustion added per natural health regeneration tick (`FoodMetaData`).
pub const CLASSIC_REGEN_EXHAUSTION: f32 = 3.0;
/// Vanilla 1.8.8 entity collision border size (`Entity.getCollisionBorderSize() = 0.1F`).
pub const CLASSIC_HITBOX_MARGIN: f32 = 0.1;

const CLASSIC_KNOCKBACK_DIRECTION_EPSILON_SQ: f64 = 1.0e-4;
const MODERN_KNOCKBACK_DIRECTION_EPSILON_SQ: f64 = 1.0e-5;
const MIN_FRICTION: f64 = 1.0e-6;
const CLASSIC_SWORD_BLOCK_ANGLE_DEGREES: f32 = 180.0;

/// Resolves the effective `(attacker_profile, victim_profile)` pair for a hit according to `policy`.
///
/// Returns `None` when [`MixedCombatPolicy::DenyCrossStyle`] forbids the hit.
#[must_use]
pub const fn resolve_combat_profiles(
    attacker: CombatProfile,
    victim: Option<CombatProfile>,
    policy: MixedCombatPolicy,
) -> Option<(CombatProfile, CombatProfile)> {
    let Some(victim) = victim else {
        return Some((attacker, attacker));
    };
    if matches!(
        (attacker.style, victim.style),
        (CombatStyle::Modern, CombatStyle::Modern) | (CombatStyle::Classic, CombatStyle::Classic)
    ) {
        return Some((attacker, victim));
    }
    match policy {
        MixedCombatPolicy::PerRole => Some((attacker, victim)),
        MixedCombatPolicy::AttackerWins => Some((attacker, attacker)),
        MixedCombatPolicy::VictimWins => Some((victim, victim)),
        MixedCombatPolicy::DenyCrossStyle => None,
    }
}

/// Applies attack-side extra knockback (sprint + Knockback enchantment) and attacker slowdown.
///
/// Dispatches between [`CombatStyle::Classic`] (MC 1.8.8 additive impulse along attacker yaw)
/// and [`CombatStyle::Modern`] (vanilla `LivingEntity::knockback` with `extra_strength`).
pub fn apply_attack_knockback(
    attacker: &Player,
    target: &dyn Entity,
    attacker_profile: &CombatProfile,
    victim_profile: &CombatProfile,
    extra_strength: f64,
    old_movement: DVec3,
) {
    if extra_strength > 0.0 {
        let kb = &attacker_profile.knockback;
        let yaw_radians = attacker.rotation().0.to_radians();
        let yaw_sin = f64::from(trig::sin(yaw_radians));
        let yaw_cos = f64::from(trig::cos(yaw_radians));

        match attacker_profile.style {
            CombatStyle::Classic => {
                // MC 1.8.8 `EntityHuman.attack`: additive impulse (`entity.g(...)`) along yaw.
                // `extra_strength` is scaled in half-levels (0.5 per level in modern caller), so
                // multiplying by `2.0 * extra_horizontal` restores `levels * extra_horizontal`.
                let levels = extra_strength * 2.0;
                let horizontal = levels * kb.extra_horizontal;
                target.push_impulse(DVec3::new(
                    -yaw_sin * horizontal,
                    kb.extra_vertical,
                    yaw_cos * horizontal,
                ));
                target.mark_velocity_sync();
            }
            CombatStyle::Modern => {
                if let Some(living_target) = target.as_living_entity() {
                    receive_knockback(
                        &living_target,
                        victim_profile,
                        extra_strength,
                        yaw_sin,
                        -yaw_cos,
                    );
                } else {
                    target.push_impulse(DVec3::new(
                        -yaw_sin * extra_strength,
                        kb.extra_vertical,
                        yaw_cos * extra_strength,
                    ));
                }
            }
        }

        let slowdown = kb.attacker_slowdown_factor;
        let current_vel = attacker.velocity();
        let slowed = DVec3::new(
            current_vel.x * slowdown,
            current_vel.y,
            current_vel.z * slowdown,
        );
        attacker.set_velocity(slowed);
        // In Classic mode, modern clients immediately re-enable sprint on a held sprint key
        // without re-sending `StartSprinting`, so forcing `set_sprinting(false)` on the server
        // permanently desyncs `is_sprinting()` after the first hit. W-tap resets are tracked via
        // `sprint_knockback_ready` instead.
        if !attacker_profile.is_classic() {
            attacker.living().set_sprinting(false);
        }
        if kb.sync_attacker_slowdown {
            let known = attacker.known_movement();
            let client_slowed = DVec3::new(known.x * slowdown, known.y, known.z * slowdown);
            attacker.send_packet(CSetEntityMotion::new(attacker.id(), client_slowed));
        }
    }

    if target.entity_type() == &vanilla_entities::PLAYER
        && target.hurt_marked()
        && let Some(player) = attacker.get_world().players.get_by_entity_id(target.id())
    {
        let velocity = target.velocity();
        player.send_packet(CSetEntityMotion::new(target.id(), velocity));
        target.clear_hurt_mark();
        // Network players simulate knockback client-side; server-controlled bots retain their
        // server-side velocity so native travel physics move them realistically.
        if !player.is_server_controlled() {
            target.set_velocity(old_movement);
        }
    }
}

/// Applies victim-side base knockback according to `profile`.
///
/// Mirrors vanilla `LivingEntity::knockback` for [`CombatStyle::Modern`] and MC 1.8.8
/// `EntityLiving::a(Entity, float, double, double)` for [`CombatStyle::Classic`].
pub fn receive_knockback(
    entity: &Living<'_>,
    profile: &CombatProfile,
    mut power: f64,
    mut xd: f64,
    mut zd: f64,
) {
    let resistance = entity.knockback_resistance();
    let kb = &profile.knockback;

    match profile.style {
        CombatStyle::Classic => {
            // MC 1.8.8 rolls resistance probabilistically (`random.nextDouble() >= resistance`).
            if rand::random::<f64>() < resistance {
                return;
            }
        }
        CombatStyle::Modern => {
            power *= 1.0 - resistance;
            if power <= 0.0 {
                return;
            }
        }
    }

    let epsilon_sq = match profile.style {
        CombatStyle::Classic => CLASSIC_KNOCKBACK_DIRECTION_EPSILON_SQ,
        CombatStyle::Modern => MODERN_KNOCKBACK_DIRECTION_EPSILON_SQ,
    };
    while xd * xd + zd * zd < epsilon_sq {
        xd = (rand::random::<f64>() - rand::random::<f64>()) * 0.01;
        zd = (rand::random::<f64>() - rand::random::<f64>()) * 0.01;
    }

    let friction = kb.friction.max(MIN_FRICTION);
    let mut old_velocity = entity.velocity();
    if kb.velocity_inheritance > 0.0
        && old_velocity.length_squared() <= f64::EPSILON
        && let Some(player) = entity.as_player()
    {
        old_velocity = player.known_movement() * kb.velocity_inheritance.clamp(0.0, 1.0);
    }

    let dir = DVec3::new(xd, 0.0, zd).normalize();
    let (horizontal_strength, vertical_strength) = match profile.style {
        CombatStyle::Classic => {
            // Preserve custom `power` scaling relative to vanilla's `0.4` base damage knockback.
            let scale = power / 0.4;
            (kb.horizontal * scale, kb.vertical * scale)
        }
        CombatStyle::Modern => {
            let scale = power / 0.4;
            (kb.horizontal * scale, kb.vertical * scale)
        }
    };

    let apply_vertical = kb.air_vertical_kb || entity.on_ground();
    let new_y = if apply_vertical {
        (old_velocity.y / friction + vertical_strength).min(kb.vertical_limit)
    } else {
        old_velocity.y
    };

    entity.set_velocity(DVec3::new(
        old_velocity.x / friction - dir.x * horizontal_strength,
        new_y,
        old_velocity.z / friction - dir.z * horizontal_strength,
    ));
    entity.mark_velocity_sync();
}

/// Builds the `minecraft:blocks_attacks` component replicating MC 1.8.8 sword blocking:
///
/// - Instant activation (`0.0`s delay), cannot be disabled by axes (`0.0` scale)
/// - 360-degree protection (`180.0`° horizontal half-angle)
/// - Reduces damage to `(damage + 1.0) * 0.5` (i.e. blocks `0.5 * damage - 0.5`)
/// - Consumes no item durability and plays no shield sound
/// - Bypassed by `minecraft:bypasses_armor` (matches 1.8.8 `!damagesource.ignoresArmor()`)
#[must_use]
pub fn classic_sword_blocks_attacks() -> BlocksAttacks {
    let reduction = DamageReduction::new(CLASSIC_SWORD_BLOCK_ANGLE_DEGREES, None, -0.5, 0.5)
        .expect("classic sword blocking reduction constants are valid");
    let item_damage = ItemDamageFunction::new(0.0, 0.0, 0.0)
        .expect("classic sword blocking item damage constants are valid");
    let bypassed_by =
        RegistryHolderSet::Tag(Cow::Owned(Identifier::vanilla_static("bypasses_armor")));
    BlocksAttacks::new(
        0.0,
        0.0,
        vec![reduction],
        item_damage,
        Some(bypassed_by),
        None,
        None,
    )
    .expect("classic sword BlocksAttacks constants are valid")
}

/// Builds the `minecraft:attack_range` component replicating MC 1.8.8's `0.1`-block
/// entity collision border (`Entity.getCollisionBorderSize()`) at standard 3.0-block reach.
#[must_use]
pub const fn classic_sword_attack_range() -> AttackRange {
    AttackRange {
        min_reach: 0.0,
        max_reach: 3.0,
        min_creative_reach: 0.0,
        max_creative_reach: 5.0,
        hitbox_margin: CLASSIC_HITBOX_MARGIN,
        mob_factor: 1.0,
    }
}
