use rustc_hash::{FxHashMap, FxHashSet};

use steel_registry::item_stack::ItemStack;
use steel_utils::Identifier;

use super::{
    LootAsyncModifier, LootAsyncOutput, LootContext, LootFuture, LootModifier, LootOutput,
    LootTableRef, ModifiedAsyncLootOutput, OperationError, OperationResult,
    spec::{
        LootPoolSpec, ModifiedOutput, RegisteredPools, apply_modifiers, emit_pools,
        emit_pools_async, resumable_tables,
    },
    vanilla,
};

/// Direct Rust implementation for tables that require no chunk I/O.
pub type LootTableFunction = fn(&mut LootContext<'_>, &mut LootOutput<'_>) -> OperationResult<()>;
/// Resumable Rust implementation, preserving its frame while chunk I/O is pending.
pub type LootTableAsyncFunction =
    for<'a> fn(&'a mut LootContext<'_>, &'a mut dyn LootAsyncOutput) -> LootFuture<'a>;

/// Table implementations, built before the registry is shared with evaluators.
///
/// A table is compiled Rust or registered pools. Either may have pools appended
/// by later registrations; its table-level modifier applies to those as well.
pub struct LootTableBehaviorRegistry {
    pub(super) functions: FxHashMap<Identifier, LootTableFunction>,
    pub(super) async_functions: FxHashMap<Identifier, LootTableAsyncFunction>,
    table_modifiers: FxHashMap<Identifier, LootModifier>,
    async_table_modifiers: FxHashMap<Identifier, LootAsyncModifier>,
    pub(super) specs: FxHashMap<Identifier, RegisteredPools>,
    pub(super) appended: FxHashMap<Identifier, Vec<LootPoolSpec>>,
    /// Tables whose registered pools, or tables they run, need chunk I/O.
    resumable_only: FxHashSet<Identifier>,
}

impl Default for LootTableBehaviorRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LootTableBehaviorRegistry {
    /// Creates a registry with direct and resumable vanilla implementations.
    #[must_use]
    pub fn new() -> Self {
        let mut registry = Self {
            functions: FxHashMap::default(),
            async_functions: FxHashMap::default(),
            table_modifiers: FxHashMap::default(),
            async_table_modifiers: FxHashMap::default(),
            specs: FxHashMap::default(),
            appended: FxHashMap::default(),
            resumable_only: FxHashSet::default(),
        };
        vanilla::register(&mut registry);
        registry
    }

    fn clear_implementation(&mut self, key: &Identifier) {
        self.table_modifiers.remove(key);
        self.async_table_modifiers.remove(key);
        self.specs.remove(key);
    }

    /// Registers only a direct implementation, removing any old resumable one.
    /// Use `register_pair` to support both execution paths.
    pub fn register(&mut self, table: LootTableRef, function: LootTableFunction) {
        self.clear_implementation(&table.key);
        self.async_functions.remove(&table.key);
        self.functions.insert(table.key.clone(), function);
    }

    /// Replaces both execution paths with a resumable implementation.
    pub fn register_async(&mut self, table: LootTableRef, function: LootTableAsyncFunction) {
        self.clear_implementation(&table.key);
        self.functions.remove(&table.key);
        self.async_functions.insert(table.key.clone(), function);
    }

    /// Registers equivalent direct and resumable implementations together.
    pub fn register_pair(
        &mut self,
        table: LootTableRef,
        direct: LootTableFunction,
        resumable: LootTableAsyncFunction,
    ) {
        self.clear_implementation(&table.key);
        self.functions.insert(table.key.clone(), direct);
        self.async_functions.insert(table.key.clone(), resumable);
    }

    /// Sets the table-level modifier of a compiled table with both paths.
    pub fn register_table_modifier(
        &mut self,
        table: LootTableRef,
        direct: LootModifier,
        resumable: LootAsyncModifier,
    ) {
        self.table_modifiers.insert(table.key.clone(), direct);
        self.async_table_modifiers
            .insert(table.key.clone(), resumable);
    }

    /// Sets the table-level modifier of a resumable-only compiled table.
    pub fn register_async_table_modifier(
        &mut self,
        table: LootTableRef,
        resumable: LootAsyncModifier,
    ) {
        self.async_table_modifiers
            .insert(table.key.clone(), resumable);
    }

    pub(super) fn register_spec(&mut self, table: LootTableRef, pools: RegisteredPools) {
        self.functions.remove(&table.key);
        self.async_functions.remove(&table.key);
        self.clear_implementation(&table.key);
        self.specs.insert(table.key.clone(), pools);
    }

    pub(super) fn append_pools(&mut self, key: Identifier, pools: Vec<LootPoolSpec>) {
        self.appended.entry(key).or_default().extend(pools);
    }

    /// Whether `key` has any implementation.
    pub(super) fn contains(&self, key: &Identifier) -> bool {
        self.specs.contains_key(key)
            || self.functions.contains_key(key)
            || self.async_functions.contains_key(key)
    }

    /// Marks tables only the resumable path can run, after all registrations.
    pub(super) fn resolve_resumption(&mut self) {
        self.resumable_only = resumable_tables(self);
    }

    /// Whether the direct path of `key` must fail before running anything.
    pub(super) fn requires_resumption(&self, key: &Identifier) -> bool {
        self.resumable_only.contains(key)
            || (!self.functions.contains_key(key)
                && !self.specs.contains_key(key)
                && self.async_functions.contains_key(key))
    }

    /// Runs `key` on the direct path. Visitation and resumption checks are the caller's.
    pub(super) fn emit(
        &self,
        key: &Identifier,
        context: &mut LootContext<'_>,
        output: &mut LootOutput<'_>,
    ) -> OperationResult<()> {
        let spec = self.specs.get(key);
        let function = self.functions.get(key).copied();
        if spec.is_none() && function.is_none() {
            return Err(OperationError::MissingTable(key.clone()));
        }
        let appended = self.appended.get(key).map_or(&[][..], Vec::as_slice);
        let body = |context: &mut LootContext<'_>, output: &mut LootOutput<'_>| {
            match (spec, function) {
                (Some(spec), _) => emit_pools(&spec.pools, context, output)?,
                (None, Some(function)) => function(context, output)?,
                (None, None) => {}
            }
            emit_pools(appended, context, output)
        };
        if let Some(spec) = spec.filter(|spec| !spec.modifiers.is_empty()) {
            return body(context, &mut |context, mut item: ItemStack| {
                apply_modifiers(&spec.modifiers, context, &mut item)?;
                output(context, item)
            });
        }
        if let Some(modifier) = self.table_modifiers.get(key).copied() {
            return body(context, &mut |context, mut item: ItemStack| {
                modifier(context, &mut item)?;
                output(context, item)
            });
        }
        body(context, output)
    }

    /// Runs `key` on the resumable path. Visitation is the caller's.
    pub(super) fn emit_async<'a>(
        &'a self,
        key: &'a Identifier,
        context: &'a mut LootContext<'_>,
        output: &'a mut dyn LootAsyncOutput,
    ) -> LootFuture<'a> {
        Box::pin(async move {
            let spec = self.specs.get(key);
            let function = self.async_functions.get(key).copied();
            if spec.is_none() && function.is_none() {
                return Err(OperationError::MissingTable(key.clone()));
            }
            let appended = self.appended.get(key).map_or(&[][..], Vec::as_slice);
            let compiled_modifier = self.async_table_modifiers.get(key).copied();
            let compiled_modifiers = compiled_modifier.as_slice();
            let mut spec_output;
            let mut compiled_output;
            let output: &mut dyn LootAsyncOutput = match spec {
                Some(spec) if !spec.modifiers.is_empty() => {
                    spec_output = ModifiedOutput::new(output, &spec.modifiers);
                    &mut spec_output
                }
                _ if !compiled_modifiers.is_empty() => {
                    compiled_output = ModifiedAsyncLootOutput::new(output, compiled_modifiers);
                    &mut compiled_output
                }
                _ => output,
            };
            match (spec, function) {
                (Some(spec), _) => emit_pools_async(&spec.pools, context, output).await?,
                (None, Some(function)) => function(context, output).await?,
                (None, None) => {}
            }
            emit_pools_async(appended, context, output).await
        })
    }
}
