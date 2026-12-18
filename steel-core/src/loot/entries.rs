use super::{
    LootContext, LootModifier, LootOutput, OperationResult,
    numbers::{luck_weight, weighted_index},
};

type CreateItems =
    dyn Fn(&mut LootContext<'_>, &mut LootOutput<'_>) -> OperationResult<()> + Send + Sync;

/// One expanded weighted entry. Its implementation is Rust code, not a loot AST.
pub struct LootCandidate {
    weight: i32,
    create: Box<CreateItems>,
    modifiers: Vec<LootModifier>,
}

impl LootCandidate {
    /// Creates a candidate using vanilla's luck-adjusted weight.
    pub fn new(
        weight: i32,
        quality: i32,
        luck: f32,
        create: impl Fn(&mut LootContext<'_>, &mut LootOutput<'_>) -> OperationResult<()>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            weight: luck_weight(weight, quality, luck),
            create: Box::new(create),
            modifiers: Vec::new(),
        }
    }

    /// Adds an enclosing entry's modifier, after its child's modifiers.
    pub fn add_modifier(&mut self, modifier: LootModifier) {
        self.modifiers.push(modifier);
    }

    fn create_items(
        &self,
        context: &mut LootContext<'_>,
        output: &mut LootOutput<'_>,
    ) -> OperationResult<()> {
        (self.create)(context, &mut |context, mut item| {
            for modifier in &self.modifiers {
                modifier(context, &mut item)?;
            }
            output(context, item)
        })
    }

    /// Selects one expanded entry. A single positive entry consumes no random value.
    pub fn select(
        candidates: &[Self],
        context: &mut LootContext<'_>,
        output: &mut LootOutput<'_>,
    ) -> OperationResult<()> {
        let weights: Vec<i32> = candidates
            .iter()
            .map(|candidate| candidate.weight)
            .collect();
        match weighted_index(&weights, context.rng) {
            Some(index) => candidates[index].create_items(context, output),
            None => Ok(()),
        }
    }
}
