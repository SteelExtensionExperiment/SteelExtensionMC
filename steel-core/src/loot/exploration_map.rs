//! Vanilla `ExplorationMapFunction`, shared by compiled and registered tables.

use steel_registry::{
    REGISTRY, TaggedRegistryExt, item_stack::ItemStack, map_decoration_type::MapDecorationTypeRef,
    structure::StructureRef,
};
use steel_utils::{BlockPos, Identifier};

use super::{LootContext, OperationError, OperationResult};
use crate::{behavior::items::MapItem, maps::MapItemSavedData};

/// Settings of one exploration-map modifier.
pub(super) struct ExplorationMap {
    pub destinations: Vec<StructureRef>,
    pub decoration: MapDecorationTypeRef,
    pub zoom: i8,
    pub search_radius: i32,
    pub skip_existing_chunks: bool,
}

/// Resolves a structure tag destination, failing like vanilla data errors do.
pub(super) fn structure_tag(tag: &Identifier) -> OperationResult<Vec<StructureRef>> {
    REGISTRY.structures.get_tag(tag).ok_or_else(|| {
        OperationError::WorldData(format!("missing exploration-map structure tag {tag}"))
    })
}

fn world_data(error: impl ToString) -> OperationError {
    OperationError::WorldData(error.to_string())
}

impl ExplorationMap {
    /// Turns `item` into a map of the nearest destination. Suspends for chunk I/O.
    pub(super) async fn apply(
        &self,
        ctx: &mut LootContext<'_>,
        item: &mut ItemStack,
    ) -> OperationResult<()> {
        let Some(origin) = ctx.origin else {
            return Ok(());
        };
        if item.is_empty() {
            return Ok(());
        }
        let Some(world) = ctx.world else {
            return ctx.unsupported("minecraft:exploration_map requires a world");
        };
        let world = world.chunk_map.world_gen_context.world();
        let origin = BlockPos::containing(origin.x, origin.y, origin.z);
        if self.skip_existing_chunks {
            world
                .claim_map_structure_at(&self.destinations, origin)
                .await
                .map_err(world_data)?;
        }
        let Some(target) = world
            .find_nearest_map_structure(
                &self.destinations,
                origin,
                self.search_radius,
                self.skip_existing_chunks,
            )
            .await
            .map_err(world_data)?
        else {
            return Ok(());
        };
        MapItem::apply_new_saved_data(&world, item, target.0.x, target.0.z, self.zoom, true, true);
        let Some(data) = MapItem::get_saved_data(&world, item) else {
            return ctx.unsupported("new exploration map lost its saved data");
        };
        MapItemSavedData::render_biome_preview(&data, &world)
            .await
            .map_err(world_data)?;
        MapItemSavedData::add_target_decoration(item, target, "+".to_owned(), self.decoration);
        Ok(())
    }
}
