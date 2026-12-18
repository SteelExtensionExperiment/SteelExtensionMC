//! Per-player [`CombatProfile`] state management and client synchronization.

use std::sync::atomic::Ordering;

use steel_protocol::packets::game::{
    CSetPlayerTeam, TeamAction, TeamCollisionRule, TeamParameters,
};
use steel_registry::data_components::vanilla_components::BLOCKS_ATTACKS;
use steel_registry::vanilla_item_tags::ItemTag;
use steel_registry::{REGISTRY, TaggedRegistryExt as _, vanilla_attributes};
use steel_utils::Identifier;

use crate::combat::{CLASSIC_ATTACK_SPEED_BONUS, CombatProfile, classic_sword_blocks_attacks};
use crate::entity::attribute::{AttributeModifier, AttributeModifierOperation};
use crate::entity::prelude::*;
use crate::inventory::container::Container;
use crate::player::Player;

const CLASSIC_ATTACK_SPEED_MODIFIER_ID: Identifier =
    Identifier::new_static("steel", "classic_attack_speed");
const NO_COLLISION_TEAM_NAME: &str = "steel_nocollide";

impl Player {
    /// Returns a copy of this player's active [`CombatProfile`].
    #[must_use]
    pub fn combat_profile(&self) -> CombatProfile {
        *self.combat_profile.lock()
    }

    /// Replaces this player's active [`CombatProfile`] and synchronizes client-visible state
    /// (attack speed modifier, collision team, and automatic sword blocking components).
    pub fn set_combat_profile(&self, profile: CombatProfile) {
        *self.combat_profile.lock() = profile;
        self.apply_combat_profile_client_state(&profile);
    }

    /// Resets this player's [`CombatProfile`] back to the server's configured default.
    pub fn reset_combat_profile(&self) {
        self.set_combat_profile(self.config.combat.default_profile());
    }

    /// Synchronizes combat profile client state when spawning into a world.
    pub(crate) fn sync_combat_profile_on_spawn(&self) {
        let profile = self.combat_profile();
        self.apply_combat_profile_client_state(&profile);
    }

    /// Consumes the server-tracked W-tap sprint-knockback flag.
    ///
    /// Returns `true` if the player may deal sprint knockback on this hit.
    pub(crate) fn consume_sprint_knockback(&self) -> bool {
        self.sprint_knockback_ready.swap(false, Ordering::AcqRel)
    }

    /// Re-arms sprint knockback when the player starts sprinting again (W-tap / S-tap).
    pub(crate) fn reset_sprint_knockback(&self) {
        self.sprint_knockback_ready.store(true, Ordering::Release);
    }

    /// Patches the currently held main-hand sword if `auto_sword_blocking` is active.
    pub(crate) fn ensure_held_sword_blocking_synced(&self) {
        if !self.combat_profile().auto_sword_blocking {
            return;
        }
        let mut changed = false;
        {
            let mut inventory = self.inventory.lock();
            let selected = usize::from(inventory.get_selected_slot());
            let mut stack = inventory.get_item(selected).clone();
            if !stack.is_empty()
                && REGISTRY.items.is_in_tag(stack.item(), ItemTag::SWORDS)
                && !stack.has(BLOCKS_ATTACKS)
            {
                stack.set(BLOCKS_ATTACKS, classic_sword_blocks_attacks());
                inventory.set_item(selected, stack);
                changed = true;
            }
        }
        if changed {
            self.broadcast_inventory_changes();
        }
    }

    fn apply_combat_profile_client_state(&self, profile: &CombatProfile) {
        self.sync_classic_attack_speed_modifier(profile.is_classic());
        self.sync_collision_team(profile.disable_collision);
        self.sync_inventory_sword_blocking(profile.auto_sword_blocking);
    }

    fn sync_classic_attack_speed_modifier(&self, enable_classic_speed: bool) {
        let living = self.living();
        let mut attributes = living.attributes().lock();
        if enable_classic_speed {
            attributes.remove_modifier(
                vanilla_attributes::ATTACK_SPEED,
                &CLASSIC_ATTACK_SPEED_MODIFIER_ID,
            );
            attributes.add_modifier(
                vanilla_attributes::ATTACK_SPEED,
                AttributeModifier {
                    id: CLASSIC_ATTACK_SPEED_MODIFIER_ID,
                    amount: CLASSIC_ATTACK_SPEED_BONUS,
                    operation: AttributeModifierOperation::AddValue,
                },
                false,
            );
        } else {
            attributes.remove_modifier(
                vanilla_attributes::ATTACK_SPEED,
                &CLASSIC_ATTACK_SPEED_MODIFIER_ID,
            );
        }
    }

    fn sync_collision_team(&self, disable_collision: bool) {
        let was_synced = self.collision_team_synced.load(Ordering::Acquire);
        let player_name = self.gameprofile.name().to_owned();

        if disable_collision {
            if !was_synced {
                let parameters = TeamParameters {
                    collision_rule: TeamCollisionRule::Never,
                    ..TeamParameters::default()
                };
                self.send_packet(CSetPlayerTeam {
                    name: NO_COLLISION_TEAM_NAME.to_owned(),
                    action: TeamAction::Add {
                        parameters,
                        entities: vec![player_name],
                    },
                });
                self.collision_team_synced.store(true, Ordering::Release);
            }
        } else if was_synced {
            self.send_packet(CSetPlayerTeam {
                name: NO_COLLISION_TEAM_NAME.to_owned(),
                action: TeamAction::Remove,
            });
            self.collision_team_synced.store(false, Ordering::Release);
        }
    }

    fn sync_inventory_sword_blocking(&self, enable_sword_blocking: bool) {
        let classic_component = classic_sword_blocks_attacks();
        let mut changed = false;
        {
            let mut inventory = self.inventory.lock();
            let size = inventory.get_container_size();
            for slot in 0..size {
                let item = inventory.get_item(slot);
                if item.is_empty() || !REGISTRY.items.is_in_tag(item.item(), ItemTag::SWORDS) {
                    continue;
                }
                if enable_sword_blocking {
                    if !item.has(BLOCKS_ATTACKS) {
                        let mut patched = item.clone();
                        patched.set(BLOCKS_ATTACKS, classic_component.clone());
                        inventory.set_item(slot, patched);
                        changed = true;
                    }
                } else if item.get(BLOCKS_ATTACKS) == Some(&classic_component) {
                    let mut restored = item.clone();
                    restored.clear(BLOCKS_ATTACKS);
                    inventory.set_item(slot, restored);
                    changed = true;
                }
            }
        }
        if changed {
            self.broadcast_inventory_changes();
        }
    }
}
