use std::{ops::Deref, sync::LazyLock};

use rustc_hash::FxHashMap;

use steel_registry::RegistryExt;
use steel_utils::{Identifier, locks::SyncMutex};

use super::{
    LootTable, LootTableBehaviorRegistry, LootTableRef,
    spec::{LootRegistrationBatch, RegisteredPools, validate_batches},
    vanilla_loot_tables,
};

type ReportFn = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Registrations queued before the registry is built; `None` once built.
static PENDING: SyncMutex<Option<Vec<(LootRegistrationBatch, ReportFn)>>> =
    SyncMutex::new(Some(Vec::new()));

/// Every loot table: vanilla tables, then registered tables and appended pools.
/// Built and frozen on first use; bootstrap forces it after content registration.
pub static LOOT_TABLES: LootTables = LootTables(LazyLock::new(LootTables::build));

/// Frozen loot-table identities with their implementations.
pub struct LootTables(LazyLock<LootState>);

struct LootState {
    tables: LootTableRegistry,
    behaviors: LootTableBehaviorRegistry,
}

impl Deref for LootTables {
    type Target = LootTableRegistry;

    fn deref(&self) -> &Self::Target {
        &self.0.tables
    }
}

impl LootTables {
    /// Queues tables and appended pools. All registrations are validated
    /// together when the registry is built, so one may name a table a later
    /// one registers; `report` then receives this registration's result.
    /// Invalid registrations add nothing.
    pub fn register(
        batch: LootRegistrationBatch,
        report: impl FnOnce(Result<(), String>) + Send + 'static,
    ) -> Result<(), String> {
        let mut pending = PENDING.lock();
        let Some(pending) = pending.as_mut() else {
            return Err("loot table registration has already finished".into());
        };
        pending.push((batch, Box::new(report)));
        Ok(())
    }

    /// Implementations of every registered table.
    pub(super) fn behaviors(&self) -> &LootTableBehaviorRegistry {
        &self.0.behaviors
    }

    /// Builds and freezes the registry if that has not happened yet.
    pub fn init(&self) {
        LazyLock::force(&self.0);
    }

    fn build() -> LootState {
        let mut tables = LootTableRegistry::new();
        vanilla_loot_tables::register_loot_tables(&mut tables);
        let mut behaviors = LootTableBehaviorRegistry::new();
        let pending = PENDING.lock().take().unwrap_or_default();
        let (batches, reports): (Vec<_>, Vec<_>) = pending.into_iter().unzip();
        let results = validate_batches(&batches, &tables);
        let mut outcomes = Vec::with_capacity(reports.len());
        for ((batch, result), report) in batches.into_iter().zip(results).zip(reports) {
            if result.is_ok() {
                Self::add(&mut tables, &mut behaviors, batch);
            }
            outcomes.push((report, result));
        }
        behaviors.resolve_resumption();
        tables.freeze();
        for (report, result) in outcomes {
            report(result);
        }
        LootState { tables, behaviors }
    }

    fn add(
        tables: &mut LootTableRegistry,
        behaviors: &mut LootTableBehaviorRegistry,
        batch: LootRegistrationBatch,
    ) {
        for table in batch.tables {
            // Identities are `'static` like vanilla's; registration runs once per process.
            let identity: LootTableRef = Box::leak(Box::new(LootTable {
                key: table.key,
                param_set: table.param_set,
                random_sequence: table.random_sequence,
            }));
            tables.register(identity);
            behaviors.register_spec(
                identity,
                RegisteredPools {
                    pools: table.pools,
                    modifiers: table.modifiers,
                },
            );
        }
        for (key, pools) in batch.appended {
            behaviors.append_pools(key, pools);
        }
    }
}

/// Registry for loot tables.
pub struct LootTableRegistry {
    tables_by_id: Vec<LootTableRef>,
    tables_by_key: FxHashMap<Identifier, usize>,
    allows_registering: bool,
}

impl LootTableRegistry {
    /// Creates an empty registry accepting table registrations.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tables_by_id: Vec::new(),
            tables_by_key: FxHashMap::default(),
            allows_registering: true,
        }
    }
}

steel_registry::impl_standard_methods!(
    LootTableRegistry,
    LootTableRef,
    tables_by_id,
    tables_by_key,
    allows_registering,
    "Cannot register duplicate loot table key: {}"
);

steel_registry::impl_registry_ext!(LootTableRegistry, LootTable, tables_by_id, tables_by_key);

#[cfg(test)]
mod tests {
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr,
    };

    use super::*;

    #[test]
    fn duplicate_key_rejection_preserves_registered_table() {
        static ORIGINAL: LootTable = LootTable {
            key: Identifier::new_static("steel", "test/duplicate"),
            param_set: Identifier::vanilla_static("generic"),
            random_sequence: None,
        };
        static DUPLICATE: LootTable = LootTable {
            key: Identifier::new_static("steel", "test/duplicate"),
            param_set: Identifier::vanilla_static("block"),
            random_sequence: None,
        };

        let mut registry = LootTableRegistry::new();
        let id = registry.register(&ORIGINAL);
        let result = catch_unwind(AssertUnwindSafe(|| registry.register(&DUPLICATE)));

        assert!(result.is_err());
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.id_from_key(&ORIGINAL.key), Some(id));
        assert!(
            registry
                .by_id(id)
                .is_some_and(|table| ptr::eq(table, &raw const ORIGINAL))
        );
        assert!(
            registry
                .by_key(&ORIGINAL.key)
                .is_some_and(|table| ptr::eq(table, &raw const ORIGINAL))
        );
    }
}
