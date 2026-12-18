use std::collections::BTreeSet;

use rustc_hash::FxHashSet;
use uuid::Uuid;

use steel_protocol::packets::game::EquipmentSlotItem;
use steel_registry::equipment::EquipmentSlotType;

use super::EntityTracker;

/// An extension may restrict who sees humanoid armor. The default uses normal
/// vanilla equipment packets, and the entity's actual equipment is never modified.
#[derive(Default, Eq, PartialEq)]
pub(crate) struct ArmorAudience(Option<BTreeSet<Uuid>>);

impl ArmorAudience {
    pub(crate) fn shows_armor(&self, viewer: Uuid) -> bool {
        self.0
            .as_ref()
            .is_none_or(|allowed| allowed.contains(&viewer))
    }

    /// A filtered delta is needed only if a restriction is active and armor changed.
    /// An empty filtered delta means viewers with hidden armor need no packet.
    pub(crate) fn hidden_delta(
        &self,
        slots: &[EquipmentSlotItem],
    ) -> Option<Vec<EquipmentSlotItem>> {
        if self.0.is_none() || !slots.iter().any(is_armor) {
            return None;
        }
        Some(
            slots
                .iter()
                .filter(|entry| !is_armor(entry))
                .cloned()
                .collect(),
        )
    }
}

pub(super) fn remove_armor(slots: &mut Vec<EquipmentSlotItem>) {
    slots.retain(|entry| !is_armor(entry));
}

fn is_armor(entry: &EquipmentSlotItem) -> bool {
    entry.slot.slot_type() == EquipmentSlotType::HumanoidArmor
}

impl EntityTracker {
    /// Serializes packet dispatch with audience transitions for the same entity.
    pub(crate) fn with_equipment_audience(
        &self,
        id: i32,
        send: impl FnOnce(&ArmorAudience, &FxHashSet<i32>),
    ) {
        self.entities.read_sync(&id, |_, tracked| {
            send(&tracked.armor_audience, &tracked.seen_by.read());
        });
    }

    pub(crate) fn set_armor_audience(
        &self,
        id: i32,
        viewers: Option<BTreeSet<Uuid>>,
        refresh: impl FnOnce(&ArmorAudience, &ArmorAudience, &FxHashSet<i32>),
    ) -> bool {
        self.entities
            .update_sync(&id, |_, tracked| {
                let next = ArmorAudience(viewers);
                if tracked.armor_audience != next {
                    let old = std::mem::replace(&mut tracked.armor_audience, next);
                    refresh(&old, &tracked.armor_audience, &tracked.seen_by.read());
                }
            })
            .is_some()
    }
}
