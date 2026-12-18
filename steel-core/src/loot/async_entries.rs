use super::{
    LootAsyncModifier, LootAsyncOutput, LootContext, LootFuture, ModifiedAsyncLootOutput,
    OperationResult,
    numbers::{luck_weight, weighted_index},
};

type CreateItems = dyn for<'a> Fn(&'a mut LootContext<'_>, &'a mut dyn LootAsyncOutput) -> LootFuture<'a>
    + Send
    + Sync;

/// One expanded weighted entry. Its implementation is Rust code, not a loot AST.
pub struct AsyncLootCandidate {
    weight: i32,
    create: Box<CreateItems>,
    modifiers: Vec<LootAsyncModifier>,
}

impl AsyncLootCandidate {
    /// Creates a candidate using vanilla's luck-adjusted weight.
    #[must_use]
    pub fn new(weight: i32, quality: i32, luck: f32, create: Box<CreateItems>) -> Self {
        Self {
            weight: luck_weight(weight, quality, luck),
            create,
            modifiers: Vec::new(),
        }
    }

    /// Adds an enclosing entry's modifier, after its child's modifiers.
    pub fn add_modifier(&mut self, modifier: LootAsyncModifier) {
        self.modifiers.push(modifier);
    }

    async fn create_items(
        &self,
        context: &mut LootContext<'_>,
        output: &mut dyn LootAsyncOutput,
    ) -> OperationResult<()> {
        let mut output = ModifiedAsyncLootOutput::new(output, &self.modifiers);
        (self.create)(context, &mut output).await
    }

    /// Selects one expanded entry. A single positive entry consumes no random value.
    pub async fn select(
        candidates: &[Self],
        context: &mut LootContext<'_>,
        output: &mut dyn LootAsyncOutput,
    ) -> OperationResult<()> {
        let weights: Vec<i32> = candidates
            .iter()
            .map(|candidate| candidate.weight)
            .collect();
        match weighted_index(&weights, context.rng) {
            Some(index) => candidates[index].create_items(context, output).await,
            None => Ok(()),
        }
    }
}
