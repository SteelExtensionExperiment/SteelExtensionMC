//! Startup validation of registered tables and the table reference graph.

use std::fmt::Write as _;

use rustc_hash::{FxHashMap, FxHashSet};

use steel_registry::RegistryExt;
use steel_utils::Identifier;

use super::{
    FloatProvider, IntProvider, LootConditionSpec, LootEntryKind, LootFunctionSpec,
    LootModifierSpec, LootPoolSpec, LootRegistrationBatch, MAX_SET_COUNT,
};
use crate::loot::{LootTableBehaviorRegistry, LootTableRegistry, vanilla_loot_tables};

/// Validates every batch together, so a batch may name tables a later batch
/// registers. Returns one result per batch, in order.
pub(in crate::loot) fn validate_batches(
    batches: &[LootRegistrationBatch],
    tables: &LootTableRegistry,
) -> Vec<Result<(), String>> {
    let mut known: FxHashSet<&Identifier> = FxHashSet::default();
    let mut results: Vec<Result<(), String>> = batches
        .iter()
        .map(|batch| {
            let mut errors = Errors::default();
            for (index, table) in batch.tables.iter().enumerate() {
                let path = format!("tables[{index}] {}", table.key);
                if table.key.namespace != batch.namespace {
                    errors.push(&path, format!("key must use namespace {}", batch.namespace));
                }
                if table.key.namespace == Identifier::VANILLA_NAMESPACE {
                    errors.push(&path, "the minecraft namespace is reserved for vanilla");
                }
                if tables.by_key(&table.key).is_some() || !known.insert(&table.key) {
                    errors.push(&path, "key is already registered");
                }
            }
            errors.finish()
        })
        .collect();
    let is_known = |key: &Identifier| tables.by_key(key).is_some() || known.contains(key);

    for (batch, result) in batches.iter().zip(&mut results) {
        let mut errors = Errors::default();
        for (index, table) in batch.tables.iter().enumerate() {
            let path = format!("tables[{index}] {}", table.key);
            check_pools(&table.pools, &path, &is_known, &mut errors);
            check_modifiers(&table.modifiers, &format!("{path}.modifiers"), &mut errors);
        }
        for (index, (key, pools)) in batch.appended.iter().enumerate() {
            let path = format!("appended[{index}] {key}");
            if !is_known(key) {
                errors.push(&path, "no table has this key");
            }
            check_pools(pools, &path, &is_known, &mut errors);
        }
        if result.is_ok() {
            *result = errors.finish();
        }
    }

    let mut graph = ReferenceGraph::compiled();
    for (index, batch) in batches.iter().enumerate() {
        for table in &batch.tables {
            graph.add_pools(&table.key, &table.pools, Some(index));
        }
        for (key, pools) in &batch.appended {
            graph.add_pools(key, pools, Some(index));
        }
    }
    for (owner, cycle) in graph.cycles() {
        if let Some(result) = results.get_mut(owner) {
            let message = format!("reference cycle {cycle}");
            match result {
                Ok(()) => *result = Err(message),
                Err(error) => {
                    error.push_str("; ");
                    error.push_str(&message);
                }
            }
        }
    }
    results
}

#[derive(Default)]
struct Errors(String);

impl Errors {
    fn push(&mut self, path: &str, message: impl AsRef<str>) {
        if !self.0.is_empty() {
            self.0.push_str("; ");
        }
        let _ = write!(self.0, "{path}: {}", message.as_ref());
    }

    fn finish(self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(self.0)
        }
    }
}

fn check_int(provider: IntProvider, path: &str, errors: &mut Errors) {
    if let IntProvider::Uniform { min, max } = provider
        && min > max
    {
        errors.push(path, format!("min {min} is above max {max}"));
    }
}

fn check_float(provider: FloatProvider, path: &str, errors: &mut Errors) {
    if let FloatProvider::Uniform { min, max } = provider
        && min > max
    {
        errors.push(path, format!("min {min} is above max {max}"));
    }
}

const fn int_max(provider: IntProvider) -> i32 {
    match provider {
        IntProvider::Constant(value) => value,
        IntProvider::Uniform { max, .. } => max,
    }
}

fn check_pools(
    pools: &[LootPoolSpec],
    path: &str,
    is_known: &impl Fn(&Identifier) -> bool,
    errors: &mut Errors,
) {
    for (index, pool) in pools.iter().enumerate() {
        let path = format!("{path}.pools[{index}]");
        check_int(pool.rolls, &format!("{path}.rolls"), errors);
        check_float(pool.bonus_rolls, &format!("{path}.bonus_rolls"), errors);
        check_conditions(&pool.conditions, &format!("{path}.conditions"), errors);
        check_modifiers(&pool.modifiers, &format!("{path}.modifiers"), errors);
        for (index, entry) in pool.entries.iter().enumerate() {
            let path = format!("{path}.entries[{index}]");
            if entry.weight < 0 {
                errors.push(&path, format!("weight {} is negative", entry.weight));
            }
            if let LootEntryKind::Table(key) = &entry.kind
                && !is_known(key)
            {
                errors.push(&path, format!("unknown loot table {key}"));
            }
            check_conditions(&entry.conditions, &format!("{path}.conditions"), errors);
            check_modifiers(&entry.modifiers, &format!("{path}.modifiers"), errors);
        }
    }
}

fn check_conditions(conditions: &[LootConditionSpec], path: &str, errors: &mut Errors) {
    for (index, condition) in conditions.iter().enumerate() {
        check_condition(condition, &format!("{path}[{index}]"), errors);
    }
}

fn check_condition(condition: &LootConditionSpec, path: &str, errors: &mut Errors) {
    match condition {
        LootConditionSpec::RandomChance(chance) => check_float(*chance, path, errors),
        LootConditionSpec::Inverted(term) => check_condition(term, &format!("{path}.term"), errors),
        LootConditionSpec::LocationCheck { .. } => {}
    }
}

fn check_modifiers(modifiers: &[LootModifierSpec], path: &str, errors: &mut Errors) {
    for (index, modifier) in modifiers.iter().enumerate() {
        let path = format!("{path}[{index}]");
        check_conditions(&modifier.conditions, &format!("{path}.conditions"), errors);
        match &modifier.function {
            LootFunctionSpec::SetCount { count, .. } => {
                check_int(*count, &path, errors);
                if int_max(*count) > MAX_SET_COUNT {
                    errors.push(&path, format!("set_count above {MAX_SET_COUNT}"));
                }
            }
            LootFunctionSpec::SetDamage { damage, .. } => check_float(*damage, &path, errors),
            LootFunctionSpec::EnchantWithLevels { levels, .. } => check_int(*levels, &path, errors),
            LootFunctionSpec::SetEnchantments { enchantments, .. } => {
                for (_, levels) in enchantments {
                    check_int(*levels, &path, errors);
                }
            }
            LootFunctionSpec::SetOminousBottleAmplifier(amplifier) => {
                check_int(*amplifier, &path, errors);
            }
            LootFunctionSpec::Filtered {
                on_pass, on_fail, ..
            } => {
                check_modifiers(on_pass, &format!("{path}.on_pass"), errors);
                check_modifiers(on_fail, &format!("{path}.on_fail"), errors);
            }
            LootFunctionSpec::EnchantRandomly { .. }
            | LootFunctionSpec::SetPotion(_)
            | LootFunctionSpec::SetStewEffect
            | LootFunctionSpec::SetInstrument(_)
            | LootFunctionSpec::SetName { .. }
            | LootFunctionSpec::ExplorationMap { .. }
            | LootFunctionSpec::Discard => {}
        }
    }
}

/// `loot_table` entry edges between tables. Registered edges record the batch
/// that added them, so a cycle is reported to a registration that caused it.
struct ReferenceGraph<'a> {
    edges: FxHashMap<&'a Identifier, Vec<(&'a Identifier, Option<usize>)>>,
}

impl<'a> ReferenceGraph<'a> {
    fn compiled() -> Self {
        let mut edges: FxHashMap<_, Vec<_>> = FxHashMap::default();
        for (table, references) in vanilla_loot_tables::TABLE_REFERENCES {
            edges
                .entry(&table.key)
                .or_default()
                .extend(references.iter().map(|reference| (&reference.key, None)));
        }
        Self { edges }
    }

    fn add_pools(&mut self, key: &'a Identifier, pools: &'a [LootPoolSpec], owner: Option<usize>) {
        let targets = pools
            .iter()
            .flat_map(|pool| &pool.entries)
            .filter_map(|entry| match &entry.kind {
                LootEntryKind::Table(target) => Some((target, owner)),
                LootEntryKind::Item(_) | LootEntryKind::Empty => None,
            });
        self.edges.entry(key).or_default().extend(targets);
    }

    /// One reported cycle per strongly connected loop, as `(owner, a -> b -> a)`.
    fn cycles(&self) -> Vec<(usize, String)> {
        let mut done = FxHashSet::default();
        let mut cycles = Vec::new();
        let mut keys: Vec<_> = self.edges.keys().copied().collect();
        keys.sort();
        for key in keys {
            let mut stack = Vec::new();
            self.visit(key, &mut stack, &mut done, &mut cycles);
        }
        cycles
    }

    fn visit(
        &self,
        key: &'a Identifier,
        stack: &mut Vec<(&'a Identifier, Option<usize>)>,
        done: &mut FxHashSet<&'a Identifier>,
        cycles: &mut Vec<(usize, String)>,
    ) {
        if done.contains(key) {
            return;
        }
        for &(target, owner) in self.edges.get(key).into_iter().flatten() {
            if let Some(start) = stack.iter().position(|(entry, _)| *entry == target) {
                let mut path: Vec<_> = stack[start..].to_vec();
                path.push((key, owner));
                let owner = path.iter().find_map(|(_, owner)| *owner);
                if let Some(owner) = owner {
                    let mut text = String::new();
                    for (entry, _) in &path {
                        let _ = write!(text, "{entry} -> ");
                    }
                    let _ = write!(text, "{target}");
                    cycles.push((owner, text));
                }
                continue;
            }
            if target == key {
                if let Some(owner) = owner {
                    cycles.push((owner, format!("{key} -> {key}")));
                }
                continue;
            }
            stack.push((key, owner));
            self.visit(target, stack, done, cycles);
            stack.pop();
        }
        done.insert(key);
    }
}

/// Tables only the resumable path can run: those with chunk I/O in registered
/// pools, compiled resumable-only tables, and every table that runs one of them.
pub(in crate::loot) fn resumable_tables(
    behaviors: &LootTableBehaviorRegistry,
) -> FxHashSet<Identifier> {
    let mut graph = ReferenceGraph::compiled();
    for (key, spec) in &behaviors.specs {
        graph.add_pools(key, &spec.pools, None);
    }
    for (key, pools) in &behaviors.appended {
        graph.add_pools(key, pools, None);
    }
    let mut callers: FxHashMap<&Identifier, Vec<&Identifier>> = FxHashMap::default();
    for (caller, targets) in &graph.edges {
        for (target, _) in targets {
            callers.entry(target).or_default().push(caller);
        }
    }
    let mut pending: Vec<&Identifier> = behaviors
        .async_functions
        .keys()
        .filter(|key| !behaviors.functions.contains_key(*key))
        .chain(
            behaviors
                .specs
                .iter()
                .filter(|(_, spec)| {
                    spec.modifiers.iter().any(suspends) || spec.pools.iter().any(pool_suspends)
                })
                .map(|(key, _)| key),
        )
        .chain(
            behaviors
                .appended
                .iter()
                .filter(|(_, pools)| pools.iter().any(pool_suspends))
                .map(|(key, _)| key),
        )
        .collect();
    let mut resumable = FxHashSet::default();
    while let Some(key) = pending.pop() {
        if !resumable.insert(key.clone()) {
            continue;
        }
        pending.extend(callers.get(key).into_iter().flatten().copied());
    }
    resumable
}

fn pool_suspends(pool: &LootPoolSpec) -> bool {
    pool.modifiers.iter().any(suspends)
        || pool
            .entries
            .iter()
            .any(|entry| entry.modifiers.iter().any(suspends))
}

fn suspends(modifier: &LootModifierSpec) -> bool {
    match &modifier.function {
        LootFunctionSpec::ExplorationMap { .. } => true,
        LootFunctionSpec::Filtered {
            on_pass, on_fail, ..
        } => on_pass.iter().chain(on_fail).any(suspends),
        _ => false,
    }
}
