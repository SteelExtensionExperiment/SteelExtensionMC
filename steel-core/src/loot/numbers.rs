//! Number providers and pool arithmetic shared by compiled and registered tables.

use steel_utils::random::Random;

/// Vanilla `UniformGenerator.getInt`: `min` when the range is empty, else inclusive.
pub(super) fn uniform_int(random: &mut (dyn Random + Send), min: i32, max: i32) -> i32 {
    if min >= max {
        min
    } else {
        random.next_i32_between(min, max)
    }
}

/// Vanilla `UniformGenerator.getFloat`: `min` when the range is empty.
pub(super) fn uniform_float(random: &mut (dyn Random + Send), min: f32, max: f32) -> f32 {
    if min >= max {
        min
    } else {
        random.next_f32() * (max - min) + min
    }
}

/// Vanilla `LootPool.addRandomItems` roll count: `rolls + floor(bonus_rolls * luck)`.
pub(super) fn pool_rolls(rolls: i32, bonus_rolls: f32, luck: f32) -> i32 {
    rolls.wrapping_add((bonus_rolls * luck).floor() as i32)
}

/// Vanilla `LootPoolSingletonContainer.getWeight`: `max(floor(weight + quality * luck), 0)`.
pub(super) fn luck_weight(weight: i32, quality: i32, luck: f32) -> i32 {
    (weight as f32 + quality as f32 * luck).floor().max(0.0) as i32
}

/// Picks an index by weight. A single positive weight consumes no random value,
/// matching vanilla `LootPool.addRandomItem`; non-positive weights are skipped.
pub(super) fn weighted_index(weights: &[i32], random: &mut (dyn Random + Send)) -> Option<usize> {
    let mut positive = weights
        .iter()
        .enumerate()
        .filter(|(_, weight)| **weight > 0);
    let (first, _) = positive.next()?;
    let Some((_, &second)) = positive.next() else {
        return Some(first);
    };
    let total = positive.fold(weights[first].wrapping_add(second), |sum, (_, weight)| {
        sum.wrapping_add(*weight)
    });
    if total == 0 {
        return None;
    }
    let mut choice = random.next_i32_bounded(total);
    for (index, weight) in weights
        .iter()
        .enumerate()
        .filter(|(_, weight)| **weight > 0)
    {
        choice -= weight;
        if choice < 0 {
            return Some(index);
        }
    }
    None
}
