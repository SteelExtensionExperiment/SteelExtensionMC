//! Configurable per-player combat profiles (Modern vs. Classic 1.8 mechanics).
//!
//! Each player carries a [`CombatProfile`] describing their [`CombatStyle`],
//! custom knockback parameters, invulnerability window, collision, sword
//! blocking, and regeneration behavior. Defaults for both styles and the
//! cross-style resolution policy live in [`CombatConfig`].

mod dispatch;

use serde::{Deserialize, Deserializer, Serialize};

pub use dispatch::{
    CLASSIC_ATTACK_EXHAUSTION, CLASSIC_ATTACK_SPEED_BONUS, CLASSIC_HITBOX_MARGIN,
    CLASSIC_REGEN_EXHAUSTION, apply_attack_knockback, classic_sword_attack_range,
    classic_sword_blocks_attacks, receive_knockback, resolve_combat_profiles,
};

/// Vanilla 1.8.8 vertical knockback ceiling (`0.4000000059604645`).
pub const CLASSIC_VERTICAL_LIMIT: f64 = 0.400_000_005_960_464_5;
/// Vanilla modern vertical knockback ceiling.
pub const MODERN_VERTICAL_LIMIT: f64 = 0.4;
/// Vanilla default velocity friction divisor applied before knockback impulse.
pub const DEFAULT_KNOCKBACK_FRICTION: f64 = 2.0;
/// Vanilla default horizontal base knockback impulse.
pub const DEFAULT_HORIZONTAL_KNOCKBACK: f64 = 0.4;
/// Vanilla default vertical base knockback impulse.
pub const DEFAULT_VERTICAL_KNOCKBACK: f64 = 0.4;
/// Vanilla default extra horizontal knockback per sprint/enchantment level.
pub const DEFAULT_EXTRA_HORIZONTAL_KNOCKBACK: f64 = 0.5;
/// Vanilla default extra vertical knockback applied on sprint/enchantment hits.
pub const DEFAULT_EXTRA_VERTICAL_KNOCKBACK: f64 = 0.1;
/// Vanilla attacker horizontal velocity multiplier on sprint/knockback hits.
pub const DEFAULT_ATTACKER_SLOWDOWN_FACTOR: f64 = 0.6;
/// Vanilla default `invulnerableTime` (`maxNoDamageTicks`).
pub const DEFAULT_MAX_NO_DAMAGE_TICKS: i32 = 20;

/// High-level combat rule set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CombatStyle {
    /// Current Minecraft combat (attack cooldown, sweeping, ground-only Y KB, fast regen).
    #[default]
    Modern,
    /// Minecraft 1.8.8-style combat (no cooldown, air Y KB, sprint-crits, sword block, 1.8 regen).
    Classic,
}

/// How hits are resolved when attacker and victim have different [`CombatStyle`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MixedCombatPolicy {
    /// Attacker's profile drives attack/extra-KB rules; victim's profile drives defense/base-KB.
    #[default]
    PerRole,
    /// Attacker's profile governs the entire hit.
    AttackerWins,
    /// Victim's profile governs the entire hit.
    VictimWins,
    /// Cross-style attacks between `Classic` and `Modern` players are blocked.
    DenyCrossStyle,
}

/// Tunable knockback parameters attached to a [`CombatProfile`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnockbackConfig {
    /// Divisor applied to the victim's existing velocity before adding knockback (`2.0` in vanilla).
    pub friction: f64,
    /// Horizontal base knockback magnitude (`0.4` in vanilla).
    pub horizontal: f64,
    /// Vertical base knockback magnitude (`0.4` in vanilla).
    pub vertical: f64,
    /// Maximum resulting vertical velocity from base knockback.
    pub vertical_limit: f64,
    /// Extra horizontal knockback per sprint/enchantment level (`0.5` in 1.8).
    pub extra_horizontal: f64,
    /// Extra vertical knockback applied on sprint/enchantment hits (`0.1` in 1.8).
    pub extra_vertical: f64,
    /// Whether vertical base knockback applies while the victim is airborne (`true` in 1.8).
    pub air_vertical_kb: bool,
    /// Fraction `[0.0, 1.0]` of a player's `known_movement` inherited before friction when their
    /// server-side `velocity` is zero. `0.0` matches raw vanilla server behavior.
    pub velocity_inheritance: f64,
    /// Horizontal velocity multiplier applied to the attacker on sprint/knockback hits (`0.6`).
    pub attacker_slowdown_factor: f64,
    /// Whether to send a `CSetEntityMotion` packet to the attacker when applying slowdown.
    pub sync_attacker_slowdown: bool,
    /// Whether a sprint-knockback hit consumes sprint-KB until the attacker resets sprint (W-tap).
    pub require_sprint_reset: bool,
}

impl KnockbackConfig {
    /// Default knockback parameters for [`CombatStyle::Modern`].
    #[must_use]
    pub const fn modern() -> Self {
        Self {
            friction: DEFAULT_KNOCKBACK_FRICTION,
            horizontal: DEFAULT_HORIZONTAL_KNOCKBACK,
            vertical: DEFAULT_VERTICAL_KNOCKBACK,
            vertical_limit: MODERN_VERTICAL_LIMIT,
            extra_horizontal: DEFAULT_EXTRA_HORIZONTAL_KNOCKBACK,
            extra_vertical: DEFAULT_EXTRA_VERTICAL_KNOCKBACK,
            air_vertical_kb: false,
            velocity_inheritance: 0.0,
            attacker_slowdown_factor: DEFAULT_ATTACKER_SLOWDOWN_FACTOR,
            sync_attacker_slowdown: false,
            require_sprint_reset: false,
        }
    }

    /// Default knockback parameters for [`CombatStyle::Classic`] (MC 1.8.8).
    #[must_use]
    pub const fn classic() -> Self {
        Self {
            friction: DEFAULT_KNOCKBACK_FRICTION,
            horizontal: DEFAULT_HORIZONTAL_KNOCKBACK,
            vertical: DEFAULT_VERTICAL_KNOCKBACK,
            vertical_limit: CLASSIC_VERTICAL_LIMIT,
            extra_horizontal: DEFAULT_EXTRA_HORIZONTAL_KNOCKBACK,
            extra_vertical: DEFAULT_EXTRA_VERTICAL_KNOCKBACK,
            air_vertical_kb: true,
            velocity_inheritance: 1.0,
            attacker_slowdown_factor: DEFAULT_ATTACKER_SLOWDOWN_FACTOR,
            sync_attacker_slowdown: false,
            require_sprint_reset: true,
        }
    }
}

impl Default for KnockbackConfig {
    fn default() -> Self {
        Self::modern()
    }
}

/// Per-player combat profile controlling PvP mechanics and knockback tuning.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombatProfile {
    /// Combat rule set (`Modern` or `Classic`).
    pub style: CombatStyle,
    /// Knockback tuning parameters.
    pub knockback: KnockbackConfig,
    /// Total invulnerability ticks (`maxNoDamageTicks`, default `20`; threshold is half).
    pub max_no_damage_ticks: i32,
    /// Disables player-to-player pushing via a client-side scoreboard team.
    pub disable_collision: bool,
    /// Automatically attaches 1.8-style `minecraft:blocks_attacks` to swords in inventory.
    pub auto_sword_blocking: bool,
    /// Automatically attaches MC 1.8.8 `0.1`-block hitbox margin via `minecraft:attack_range` to swords.
    pub classic_hitbox_margin: bool,
    /// Uses 1.8.8 natural regeneration (no saturation fast-regen, `3.0` exhaustion per heal).
    pub legacy_regen: bool,
    /// Reserved foundation flag for optional 1.8 sword/sharpness/armor damage formulas.
    pub legacy_combat_damage: bool,
}

impl CombatProfile {
    /// Vanilla modern combat profile.
    #[must_use]
    pub const fn modern() -> Self {
        Self {
            style: CombatStyle::Modern,
            knockback: KnockbackConfig::modern(),
            max_no_damage_ticks: DEFAULT_MAX_NO_DAMAGE_TICKS,
            disable_collision: false,
            auto_sword_blocking: false,
            classic_hitbox_margin: false,
            legacy_regen: false,
            legacy_combat_damage: false,
        }
    }

    /// Minecraft 1.8.8 classic combat profile.
    #[must_use]
    pub const fn classic() -> Self {
        Self {
            style: CombatStyle::Classic,
            knockback: KnockbackConfig::classic(),
            max_no_damage_ticks: DEFAULT_MAX_NO_DAMAGE_TICKS,
            disable_collision: true,
            auto_sword_blocking: true,
            classic_hitbox_margin: true,
            legacy_regen: true,
            legacy_combat_damage: false,
        }
    }

    /// Returns `true` when this profile uses [`CombatStyle::Classic`].
    #[must_use]
    pub const fn is_classic(&self) -> bool {
        matches!(self.style, CombatStyle::Classic)
    }

    /// Returns the invulnerability half-window threshold (`max_no_damage_ticks / 2`).
    #[must_use]
    pub const fn no_damage_threshold(&self) -> i32 {
        self.max_no_damage_ticks / 2
    }
}

impl Default for CombatProfile {
    fn default() -> Self {
        Self::modern()
    }
}

/// Server-wide combat defaults stored in `RuntimeConfig`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CombatConfig {
    /// Default style assigned to players on join.
    pub default_style: CombatStyle,
    /// How hits are resolved when attacker and victim use different styles.
    pub mixed_policy: MixedCombatPolicy,
    /// Default profile used as fallback for [`CombatStyle::Modern`].
    #[serde(
        default = "CombatProfile::modern",
        deserialize_with = "deserialize_modern_profile"
    )]
    pub modern: CombatProfile,
    /// Default profile used as fallback for [`CombatStyle::Classic`].
    #[serde(
        default = "CombatProfile::classic",
        deserialize_with = "deserialize_classic_profile"
    )]
    pub classic: CombatProfile,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct KnockbackConfigPatch {
    friction: Option<f64>,
    horizontal: Option<f64>,
    vertical: Option<f64>,
    vertical_limit: Option<f64>,
    extra_horizontal: Option<f64>,
    extra_vertical: Option<f64>,
    air_vertical_kb: Option<bool>,
    velocity_inheritance: Option<f64>,
    attacker_slowdown_factor: Option<f64>,
    sync_attacker_slowdown: Option<bool>,
    require_sprint_reset: Option<bool>,
}

impl KnockbackConfigPatch {
    fn apply_to(self, mut base: KnockbackConfig) -> KnockbackConfig {
        if let Some(v) = self.friction {
            base.friction = v;
        }
        if let Some(v) = self.horizontal {
            base.horizontal = v;
        }
        if let Some(v) = self.vertical {
            base.vertical = v;
        }
        if let Some(v) = self.vertical_limit {
            base.vertical_limit = v;
        }
        if let Some(v) = self.extra_horizontal {
            base.extra_horizontal = v;
        }
        if let Some(v) = self.extra_vertical {
            base.extra_vertical = v;
        }
        if let Some(v) = self.air_vertical_kb {
            base.air_vertical_kb = v;
        }
        if let Some(v) = self.velocity_inheritance {
            base.velocity_inheritance = v;
        }
        if let Some(v) = self.attacker_slowdown_factor {
            base.attacker_slowdown_factor = v;
        }
        if let Some(v) = self.sync_attacker_slowdown {
            base.sync_attacker_slowdown = v;
        }
        if let Some(v) = self.require_sprint_reset {
            base.require_sprint_reset = v;
        }
        base
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CombatProfilePatch {
    style: Option<CombatStyle>,
    knockback: Option<KnockbackConfigPatch>,
    max_no_damage_ticks: Option<i32>,
    disable_collision: Option<bool>,
    auto_sword_blocking: Option<bool>,
    classic_hitbox_margin: Option<bool>,
    legacy_regen: Option<bool>,
    legacy_combat_damage: Option<bool>,
}

impl CombatProfilePatch {
    fn apply_to(self, mut base: CombatProfile) -> CombatProfile {
        if let Some(v) = self.style {
            base.style = v;
        }
        if let Some(kb) = self.knockback {
            base.knockback = kb.apply_to(base.knockback);
        }
        if let Some(v) = self.max_no_damage_ticks {
            base.max_no_damage_ticks = v;
        }
        if let Some(v) = self.disable_collision {
            base.disable_collision = v;
        }
        if let Some(v) = self.auto_sword_blocking {
            base.auto_sword_blocking = v;
        }
        if let Some(v) = self.classic_hitbox_margin {
            base.classic_hitbox_margin = v;
        }
        if let Some(v) = self.legacy_regen {
            base.legacy_regen = v;
        }
        if let Some(v) = self.legacy_combat_damage {
            base.legacy_combat_damage = v;
        }
        base
    }
}

fn deserialize_modern_profile<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<CombatProfile, D::Error> {
    let patch = CombatProfilePatch::deserialize(deserializer)?;
    Ok(patch.apply_to(CombatProfile::modern()))
}

fn deserialize_classic_profile<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<CombatProfile, D::Error> {
    let patch = CombatProfilePatch::deserialize(deserializer)?;
    Ok(patch.apply_to(CombatProfile::classic()))
}

impl Default for CombatConfig {
    fn default() -> Self {
        Self {
            default_style: CombatStyle::Modern,
            mixed_policy: MixedCombatPolicy::PerRole,
            modern: CombatProfile::modern(),
            classic: CombatProfile::classic(),
        }
    }
}

impl CombatConfig {
    /// Returns the default profile for a newly joined player.
    #[must_use]
    pub const fn default_profile(&self) -> CombatProfile {
        self.profile_for(self.default_style)
    }

    /// Returns the configured fallback profile for `style`.
    #[must_use]
    pub const fn profile_for(&self, style: CombatStyle) -> CombatProfile {
        match style {
            CombatStyle::Modern => self.modern,
            CombatStyle::Classic => self.classic,
        }
    }
}

#[cfg(test)]
mod tests;
