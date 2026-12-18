use std::f64::consts::PI;

use steel_registry::vanilla_entity_data::PlayerEntityData;
use steel_registry::{vanilla_damage_types, vanilla_entities};
use steel_utils::types::Difficulty;

use crate::combat::{
    CLASSIC_HITBOX_MARGIN, CLASSIC_REGEN_EXHAUSTION, CombatConfig, CombatProfile, CombatStyle,
    MixedCombatPolicy, classic_sword_attack_range, classic_sword_blocks_attacks,
    resolve_combat_profiles,
};
use crate::entity::LivingEntityBase;
use crate::player::food_data::{FoodData, FoodTickResult};

#[test]
fn mixed_combat_policy_resolves_cross_style_and_preserves_custom_same_style() {
    let mut classic_a = CombatProfile::classic();
    classic_a.knockback.horizontal = 0.55;
    let mut classic_b = CombatProfile::classic();
    classic_b.knockback.horizontal = 0.35;
    let modern = CombatProfile::modern();

    // Same style always keeps per-player custom knockback values.
    let same = resolve_combat_profiles(
        classic_a,
        Some(classic_b),
        MixedCombatPolicy::DenyCrossStyle,
    )
    .expect("same-style combat must not be denied");
    assert!((same.0.knockback.horizontal - 0.55).abs() < f64::EPSILON);
    assert!((same.1.knockback.horizontal - 0.35).abs() < f64::EPSILON);

    // Cross-style obeys policy.
    let per_role = resolve_combat_profiles(classic_a, Some(modern), MixedCombatPolicy::PerRole)
        .expect("PerRole allows cross-style");
    assert_eq!(per_role.0.style, CombatStyle::Classic);
    assert_eq!(per_role.1.style, CombatStyle::Modern);

    let attacker_wins =
        resolve_combat_profiles(classic_a, Some(modern), MixedCombatPolicy::AttackerWins)
            .expect("AttackerWins allows cross-style");
    assert_eq!(attacker_wins.0.style, CombatStyle::Classic);
    assert_eq!(attacker_wins.1.style, CombatStyle::Classic);

    let victim_wins =
        resolve_combat_profiles(classic_a, Some(modern), MixedCombatPolicy::VictimWins)
            .expect("VictimWins allows cross-style");
    assert_eq!(victim_wins.0.style, CombatStyle::Modern);
    assert_eq!(victim_wins.1.style, CombatStyle::Modern);

    assert!(
        resolve_combat_profiles(classic_a, Some(modern), MixedCombatPolicy::DenyCrossStyle)
            .is_none()
    );
}

#[test]
fn classic_sword_blocking_matches_1_8_8_damage_formula() {
    steel_registry::init_vanilla_registry();
    let blocks = classic_sword_blocks_attacks();
    assert_eq!(blocks.block_delay_ticks(), 0);
    assert_eq!(blocks.disable_blocking_for_ticks(5.0), 0);
    assert_eq!(blocks.item_damage().apply(20.0), 0);

    // 1.8.8 `EntityHuman.d`: `f = (1.0 + f) * 0.5`, so blocked = `0.5 * f - 0.5` (clamped >= 0).
    let melee = &vanilla_damage_types::PLAYER_ATTACK;
    // 360-degree protection: even an attack from directly behind (PI radians) is blocked.
    let blocked_at_6 = blocks.resolve_blocked_damage(melee, 6.0, PI);
    assert!((6.0 - blocked_at_6 - 3.5).abs() < 1.0e-5);

    let blocked_at_8 = blocks.resolve_blocked_damage(melee, 8.0, 0.0);
    assert!((8.0 - blocked_at_8 - 4.5).abs() < 1.0e-5);

    // Damage <= 1.0 is not reduced below itself (`(1 + 1) * 0.5 = 1.0`).
    let blocked_at_1 = blocks.resolve_blocked_damage(melee, 1.0, 0.0);
    assert!(blocked_at_1.abs() < 1.0e-5);

    // Damage bypassing armor bypasses 1.8.8 sword blocking.
    assert!(blocks.is_bypassed_by(&vanilla_damage_types::STARVE));
}

#[test]
fn legacy_regen_disables_fast_regen_and_uses_classic_exhaustion() {
    let mut modern_food = FoodData::new();
    let mut classic_food = FoodData::new();

    // After 10 ticks at full hunger + saturation, modern heals via fast-regen; classic does not.
    let mut modern_healed_at_10 = false;
    let mut classic_healed_at_10 = false;
    for _ in 0..10 {
        if matches!(
            modern_food.tick_with_legacy_regen(Difficulty::Normal, true, 14.0, 20.0, false),
            FoodTickResult::Heal { .. }
        ) {
            modern_healed_at_10 = true;
        }
        if matches!(
            classic_food.tick_with_legacy_regen(Difficulty::Normal, true, 14.0, 20.0, true),
            FoodTickResult::Heal { .. }
        ) {
            classic_healed_at_10 = true;
        }
    }
    assert!(modern_healed_at_10);
    assert!(!classic_healed_at_10);

    // Classic heals on tick 80 with 1.0 HP and 3.0 exhaustion.
    let mut classic_heal = None;
    for _ in 10..80 {
        if let result @ FoodTickResult::Heal { .. } =
            classic_food.tick_with_legacy_regen(Difficulty::Normal, true, 14.0, 20.0, true)
        {
            classic_heal = Some(result);
        }
    }
    assert_eq!(
        classic_heal,
        Some(FoodTickResult::Heal {
            amount: 1.0,
            exhaustion: CLASSIC_REGEN_EXHAUSTION,
        })
    );
}

#[test]
fn custom_max_no_damage_ticks_controls_invulnerability_window() {
    steel_registry::init_vanilla_registry();
    let mut entity_data = PlayerEntityData::new();
    let base = LivingEntityBase::new(&vanilla_entities::PLAYER, &mut entity_data);

    // First hit sets invulnerable_time = 6 (threshold = 3).
    assert_eq!(
        base.apply_damage_cooldown_with_max(4.0, false, 6),
        Some((true, 4.0))
    );
    assert_eq!(base.invulnerable_time(), 6);

    // While invulnerable_time > 3, equal damage is ignored; higher damage deals only the delta.
    assert_eq!(base.apply_damage_cooldown_with_max(4.0, false, 6), None);
    assert_eq!(
        base.apply_damage_cooldown_with_max(6.0, false, 6),
        Some((false, 2.0))
    );

    // After 3 ticks, invulnerable_time == 3 (not > 3), so full hit lands again.
    for _ in 0..3 {
        base.decrement_invulnerable_time();
    }
    assert_eq!(
        base.apply_damage_cooldown_with_max(4.0, false, 6),
        Some((true, 4.0))
    );
}

#[test]
fn combat_config_deserializes_partial_toml_overrides() {
    let toml_str = r#"
        default_style = "classic"
        mixed_policy = "deny_cross_style"

        [classic]
        auto_sword_blocking = false

        [classic.knockback]
        horizontal = 0.45
        vertical = 0.38
    "#;
    let parsed: CombatConfig = toml::from_str(toml_str).expect("combat config parses");
    assert_eq!(parsed.default_style, CombatStyle::Classic);
    assert_eq!(parsed.mixed_policy, MixedCombatPolicy::DenyCrossStyle);
    assert!(!parsed.classic.auto_sword_blocking);
    assert!((parsed.classic.knockback.horizontal - 0.45).abs() < f64::EPSILON);
    assert!((parsed.classic.knockback.vertical - 0.38).abs() < f64::EPSILON);
    // Unspecified fields keep classic defaults.
    assert!(parsed.classic.knockback.air_vertical_kb);
    assert!((parsed.classic.knockback.velocity_inheritance - 1.0).abs() < f64::EPSILON);
    assert!(parsed.classic.disable_collision);
    assert!(parsed.classic.classic_hitbox_margin);
}

#[test]
fn classic_sword_attack_range_uses_1_8_8_hitbox_margin() {
    let range = classic_sword_attack_range();
    assert!((range.max_reach - 3.0).abs() < f32::EPSILON);
    assert!((range.hitbox_margin - CLASSIC_HITBOX_MARGIN).abs() < f32::EPSILON);
}
