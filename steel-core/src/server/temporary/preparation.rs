//! World preparation owns generation and preload leases until tick-stage publication.
use super::{RuntimeStorage, RuntimeWorldRequest, Server, WorldSource};
use crate::{
    chunk::{
        chunk_request::{ChunkRequestHandle, ChunkTicketKind},
        status::ChunkStatus,
    },
    chunk_saver::registry::{WorldStorageOutput, world_folder},
    config::WorldStorageConfig,
    level_data::{GameTimeSource, RespawnData, WorldGenerationSettings},
    loot::random_sequences::RandomSequences,
    world::{
        World, WorldConfig,
        template::{REGION_DIRECTORY, WorldTemplate},
    },
    worldgen::generator::registry::ValidatedWorldGeneratorConfig,
};
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};
use steel_utils::{ChunkPos, Identifier};
use tokio::fs;
use tokio_util::task::TaskTracker;
pub(super) struct PreparedWorld {
    pub(super) world: Arc<World>,
    pub(super) published: bool,
    pub(super) spawn_ticket: Option<ChunkRequestHandle>,
    cleanup: TaskTracker,
}
impl Drop for PreparedWorld {
    fn drop(&mut self) {
        if !self.published {
            self.world.chunk_map.stop_generation_refill_loop();
            self.world.chunk_map.task_tracker.close();
            let world = Arc::clone(&self.world);
            self.cleanup.spawn_on(
                async move {
                    world.chunk_map.task_tracker.wait().await;
                },
                self.world.chunk_map.chunk_runtime.handle(),
            );
        }
    }
}
impl PreparedWorld {
    pub(super) async fn prepare(
        server: Arc<Server>,
        source: Arc<World>,
        request: RuntimeWorldRequest,
        validated: ValidatedWorldGeneratorConfig,
        game_time_source: GameTimeSource,
        random_sequences: Arc<RandomSequences>,
    ) -> Result<Self, String> {
        let disk_folder = match (&request.source, request.storage) {
            (_, RuntimeStorage::Ram) => None,
            (WorldSource::Template(template), RuntimeStorage::Disk) => {
                Some(Self::write_disk_clone(&server, &request.key, template).await?)
            }
            (WorldSource::Generator { .. }, RuntimeStorage::Disk) => {
                return Err("disk storage is only available for template clones".into());
            }
        };
        let prepared = Self::build(
            server,
            source,
            request,
            validated,
            game_time_source,
            random_sequences,
            disk_folder.clone(),
        )
        .await;
        if prepared.is_err()
            && let Some(folder) = disk_folder
        {
            Self::remove_created_folder(&folder).await;
        }
        prepared
    }

    /// Creates the clone's world folder, refusing an existing one, and writes the template's
    /// chunks into its region directory.
    async fn write_disk_clone(
        server: &Server,
        key: &Identifier,
        template: &WorldTemplate,
    ) -> Result<PathBuf, String> {
        let save_path = server
            .save_path
            .as_deref()
            .ok_or("server has no save path for disk worlds")?;
        let folder = world_folder(save_path, &key.namespace, &key.path);
        if let Some(parent) = folder.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::create_dir(&folder).await.map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                format!("world folder {} already exists", folder.display())
            } else {
                format!("cannot create {}: {e}", folder.display())
            }
        })?;
        if let Err(error) = template.write_regions(&folder.join(REGION_DIRECTORY)).await {
            Self::remove_created_folder(&folder).await;
            return Err(format!("cannot write disk clone {key}: {error}"));
        }
        Ok(folder)
    }

    /// Removes a folder this preparation created, so a failed clone leaves nothing behind.
    async fn remove_created_folder(folder: &Path) {
        if let Err(error) = fs::remove_dir_all(folder).await {
            log::error!(
                "Failed to remove disk clone folder {}: {error}",
                folder.display()
            );
        }
    }

    /// The generator of unsaved chunks and the storage a world from `source` uses.
    fn storage(
        source: &WorldSource,
        disk_folder: Option<PathBuf>,
    ) -> (Identifier, WorldStorageOutput) {
        match (source, disk_folder) {
            (WorldSource::Generator { generator, .. }, _) => (
                generator.clone(),
                WorldStorageOutput {
                    storage: WorldStorageConfig::RamOnly,
                    level_data_path: None,
                },
            ),
            (WorldSource::Template(template), None) => (
                template.generation.generator.clone(),
                WorldStorageOutput {
                    storage: WorldStorageConfig::RamClone {
                        template: Arc::clone(template),
                    },
                    level_data_path: None,
                },
            ),
            (WorldSource::Template(template), Some(folder)) => (
                template.generation.generator.clone(),
                WorldStorageOutput::disk(folder),
            ),
        }
    }

    async fn build(
        server: Arc<Server>,
        source: Arc<World>,
        request: RuntimeWorldRequest,
        validated: ValidatedWorldGeneratorConfig,
        game_time_source: GameTimeSource,
        random_sequences: Arc<RandomSequences>,
        disk_folder: Option<PathBuf>,
    ) -> Result<Self, String> {
        let output = server.world_generators.create(
            None,
            &validated,
            request.seed,
            Arc::clone(&source.chunk_map.generation_pool),
        )?;
        let (generator, storage) = Self::storage(&request.source, disk_folder);
        let generation_settings = WorldGenerationSettings::from_generator_config(
            generator,
            &output.config,
            output.dimension_type.key.clone(),
            output.dimension_type.min_y,
            output.dimension_type.height,
        );
        let world = World::new_with_config_and_encoding_pool(
            Arc::clone(&source.chunk_map.chunk_runtime),
            request.key.clone(),
            output.dimension_type,
            request.seed,
            WorldConfig {
                damage_history: Arc::clone(&server.damage_history),
                game_time_source,
                storage: storage.storage,
                level_data_path: storage
                    .level_data_path
                    .map(|path| path.to_string_lossy().into_owned()),
                generator: Arc::new(output.generator),
                generation_settings,
                view_distance: server.config.view_distance,
                simulation_distance: server.config.simulation_distance,
                max_chained_neighbor_updates: server.config.max_chained_neighbor_updates,
                compression: server.config.compression,
                is_flat: output.is_flat,
                sea_level: output.sea_level,
                default_gamemode: request.default_gamemode,
                difficulty: request.difficulty,
            },
            Arc::clone(&source.chunk_map.generation_pool),
            Arc::clone(&server.chunk_encoding_pool),
        )
        .await
        .map_err(|e| e.to_string())?;
        let mut prepared = PreparedWorld {
            world,
            published: false,
            spawn_ticket: None,
            cleanup: server.temporary_worlds.cleanup.clone(),
        };
        let world = &prepared.world;
        world
            .extensions
            .set(Arc::clone(&server.extensions))
            .map_err(|_| "world extensions already set")?;
        *world.random_sequences.write() = Some(random_sequences);
        {
            let mut data = world.level_data.write();
            data.data_mut().set_spawn_pos(request.spawn);
            data.data_mut().spawn.angle = request.spawn_angle;
            data.data_mut().set_respawn_data(RespawnData::of(
                request.key.clone(),
                request.spawn,
                request.spawn_angle,
                0.0,
            ));
            data.data_mut().initialized = true;
        }
        if let WorldSource::Template(template) = &request.source {
            world
                .replace_world_border(template.world_border)
                .map_err(|error| {
                    format!("invalid world border in template {}: {error}", template.key)
                })?;
        }
        // Prepare the authored spawn before anyone can enter the world.
        let chunk = ChunkPos::from_block_pos(request.spawn);
        prepared.spawn_ticket = Some(world.chunk_map.request_square(
            chunk,
            1,
            ChunkStatus::Full,
            ChunkTicketKind::Pregen,
        ));
        world
            .chunk_map
            .with_full_chunks_in_radius(chunk, 1, || ())
            .await
            .ok_or("failed to prepare temporary spawn chunks")?;
        Ok(prepared)
    }
}
