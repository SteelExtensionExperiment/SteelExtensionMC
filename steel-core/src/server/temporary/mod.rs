//! Temporary domains use real worlds and RAM persistence. Preparation is asynchronous;
//! publication and retirement run only from the server job stage between world ticks.
use super::{
    PlayerAdmissionState, Server,
    jobs::{JobPoll, ServerJob, ServerJobContext},
    world_operations::WorldOperationId,
    worlds::RuntimePlacement,
};
use crate::{
    chunk::chunk_request::ChunkRequestHandle, level_data::GameTimeSource,
    loot::random_sequences::RandomSequences, world::World,
};
use rustc_hash::{FxHashMap, FxHashSet};
use tokio::task::JoinHandle;
use tokio_util::task::TaskTracker;
mod clone;
mod preparation;
mod removal;
mod request;
pub use clone::CloneOverrides;
use preparation::PreparedWorld;
pub use request::{DomainTarget, RuntimeStorage, RuntimeWorldRequest, WorldSource};
use std::sync::{Arc, Weak, mpsc};
use steel_utils::{
    BlockPos, Identifier,
    locks::SyncMutex,
    types::{Difficulty, GameType},
};

/// A world prepared using a registered generator, with no disk-backed state.
pub struct TemporaryWorldRequest {
    /// Unique `domain:world` identity.
    pub key: Identifier,
    /// Whether this creates the domain's primary world.
    pub primary: bool,
    /// Registered world generator.
    pub generator: Identifier,
    /// Generator-specific configuration.
    pub config: toml::Value,
    /// World seed.
    pub seed: i64,
    /// Explicit spawn supplied by the map author.
    pub spawn: BlockPos,
    /// Game mode for first visits to this world.
    pub default_gamemode: GameType,
    /// Initial world difficulty.
    pub difficulty: Difficulty,
}
#[derive(Default)]
pub(super) struct TemporaryWorlds {
    state: SyncMutex<State>,
    pub(super) cleanup: TaskTracker,
}
#[derive(Default)]
struct State {
    domains: FxHashMap<String, DomainState>,
    /// Keys of worlds being prepared, so a duplicate request fails before preparation.
    pending_worlds: FxHashSet<Identifier>,
    /// Keeps each runtime world's spawn chunks loaded until the world is removed.
    spawn_tickets: FxHashMap<Identifier, ChunkRequestHandle>,
}
struct DomainState {
    closing: bool,
    creating: usize,
    /// Worlds of this domain whose removal is in progress.
    removing: usize,
}
impl TemporaryWorlds {
    pub(super) fn is_closing(&self, domain: &str) -> bool {
        self.state
            .lock()
            .domains
            .get(domain)
            .is_some_and(|d| d.closing)
    }
}
impl Server {
    /// Starts preparing a RAM-only world. The operation publishes it at a tick boundary.
    pub fn create_temporary_world(
        self: &Arc<Self>,
        request: TemporaryWorldRequest,
    ) -> Result<WorldOperationId, String> {
        self.create_runtime_world(request.into())
    }
    /// The clock a new world runs on and the loot random sequences it shares.
    fn clock_and_sequences(
        &self,
        request: &RuntimeWorldRequest,
        domain: &str,
    ) -> Result<(GameTimeSource, Arc<RandomSequences>), String> {
        Ok(match request.target {
            DomainTarget::NewTemporary => (
                GameTimeSource::Primary,
                Arc::new(RandomSequences::new(request.seed)),
            ),
            DomainTarget::TemporarySibling | DomainTarget::Existing => {
                if !self.worlds.has_domain(domain) {
                    return Err(format!("domain {domain} is not loaded"));
                }
                // A temporary domain keeps its loot random sequences on its default world, so a
                // domain whose default world was removed cannot take new worlds.
                let default = self.worlds.default_world(domain).ok_or_else(|| {
                    format!(
                        "domain {domain} has no default world, so it has no loot random sequences to share"
                    )
                })?;
                let sequences = default
                    .random_sequences
                    .read()
                    .as_ref()
                    .map(Arc::clone)
                    .ok_or("domain has no loot random sequences")?;
                let clock = if request.target == DomainTarget::Existing {
                    GameTimeSource::Primary
                } else {
                    GameTimeSource::Derived(Arc::clone(&default.game_time))
                };
                (clock, sequences)
            }
        })
    }
    /// Starts preparing a RAM-only runtime world. The operation publishes it at a tick boundary.
    ///
    /// # Errors
    /// Fails immediately, without an operation, when the key is loaded or pending, the domain
    /// rules of the target are not met, the generator config is invalid, or the spawn is outside
    /// the dimension's build height.
    pub fn create_runtime_world(
        self: &Arc<Self>,
        request: RuntimeWorldRequest,
    ) -> Result<WorldOperationId, String> {
        if !World::is_in_spawnable_bounds(request.spawn) {
            return Err("spawn is outside world bounds".into());
        }
        let domain = request.key.namespace.to_string();
        let primary = request.target == DomainTarget::NewTemporary;
        if primary && self.player_data_storage.is_temporary_domain(&domain) {
            return Err("temporary domain identity has already been used".into());
        }
        if self.worlds.get(&request.key).is_some() {
            return Err(format!("world {} already exists", request.key));
        }
        let source = self.overworld();
        let (generator, config) = request.source.generator_config();
        let validated = self.world_generators.validate_config(generator, config)?;
        let dimension = validated.dimension_type();
        if !(dimension.min_y..dimension.min_y + dimension.height).contains(&request.spawn.y()) {
            return Err("spawn is outside the dimension build height".into());
        }
        let (game_time_source, random_sequences) = self.clock_and_sequences(&request, &domain)?;
        let id = {
            let mut state = self.temporary_worlds.state.lock();
            if state.pending_worlds.contains(&request.key) {
                return Err(format!("world {} is already being created", request.key));
            }
            if primary {
                if self.worlds.has_domain(&domain) || state.domains.contains_key(&domain) {
                    return Err("domain identity is already in use".into());
                }
            } else {
                // Lasting domains have no entry here; they are never closed.
                match state.domains.get(&domain) {
                    Some(entry) if entry.closing => {
                        return Err("temporary domain is closing".into());
                    }
                    None if request.target == DomainTarget::TemporarySibling => {
                        return Err("worlds can only be added to temporary domains".into());
                    }
                    _ => {}
                }
            }
            let id = self.world_operations.allocate()?;
            state.pending_worlds.insert(request.key.clone());
            if primary {
                state.domains.insert(
                    domain.clone(),
                    DomainState {
                        closing: false,
                        creating: 1,
                        removing: 0,
                    },
                );
            } else if let Some(entry) = state.domains.get_mut(&domain) {
                entry.creating += 1;
            }
            id
        };
        let key = request.key.clone();
        let (sender, receiver) = mpsc::channel();
        let server = Arc::clone(self);
        let task = self.temporary_worlds.cleanup.spawn(async move {
            let result = PreparedWorld::prepare(
                server,
                source,
                request,
                validated,
                game_time_source,
                random_sequences,
            )
            .await;
            let _ = sender.send(result);
        });
        self.jobs.spawn(CreateWorldJob {
            server: Arc::downgrade(self),
            id,
            key,
            domain,
            primary,
            receiver,
            task,
        });
        Ok(id)
    }
    /// Retires a temporary domain once all players and domain transitions have left it.
    /// No new entries are accepted after this call.
    pub fn destroy_temporary_domain(
        self: &Arc<Self>,
        domain: &str,
    ) -> Result<WorldOperationId, String> {
        let id = {
            let mut state = self.temporary_worlds.state.lock();
            let entry = state
                .domains
                .get_mut(domain)
                .ok_or("domain is not temporary")?;
            if entry.closing {
                return Err("domain is already closing".into());
            }
            entry.closing = true;
            self.world_operations.allocate()?
        };
        self.jobs.spawn(DestroyDomainJob {
            server: Arc::downgrade(self),
            domain: domain.to_owned(),
            id,
        });
        Ok(id)
    }
}
struct CreateWorldJob {
    server: Weak<Server>,
    id: WorldOperationId,
    key: Identifier,
    domain: String,
    primary: bool,
    receiver: mpsc::Receiver<Result<PreparedWorld, String>>,
    task: JoinHandle<()>,
}
impl ServerJob for CreateWorldJob {
    fn poll(&mut self, _: &mut ServerJobContext) -> JobPoll {
        let result = match self.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return JobPoll::Pending,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("temporary world preparation stopped".into())
            }
        };
        let Some(server) = self.server.upgrade() else {
            return JobPoll::Finished;
        };
        let result = result.and_then(|mut prepared| {
            let world = &prepared.world;
            if server.cancel_token.is_cancelled() {
                return Err("server is stopping".into());
            }
            if self.primary {
                server
                    .player_data_storage
                    .register_temporary_domain(&self.domain)
                    .map_err(|e| e.to_string())?;
                server.scoreboards.insert_temporary(&self.domain);
                server.command_storage.insert_temporary(&self.domain);
            }
            let key = world.key.clone();
            let placement = if self.primary {
                RuntimePlacement::NewDomainDefault
            } else {
                RuntimePlacement::Member
            };
            server
                .worlds
                .publish_runtime_world(Arc::clone(world), placement)?;
            server.fire_world_load(world);
            if let Some(ticket) = prepared.spawn_ticket.take() {
                server
                    .temporary_worlds
                    .state
                    .lock()
                    .spawn_tickets
                    .insert(key.clone(), ticket);
            }
            prepared.published = true;
            Ok(key)
        });
        {
            let mut state = server.temporary_worlds.state.lock();
            state.pending_worlds.remove(&self.key);
            if let Some(domain) = state.domains.get_mut(&self.domain) {
                domain.creating -= 1;
            }
        }
        if result.is_err() && self.primary {
            server
                .temporary_worlds
                .state
                .lock()
                .domains
                .remove(&self.domain);
            server.scoreboards.remove_temporary(&self.domain);
            server.command_storage.remove_temporary(&self.domain);
            server
                .player_data_storage
                .retire_temporary_domain(&self.domain);
        }
        server.world_operations.finish(self.id, result);
        JobPoll::Finished
    }
    fn cancel(&mut self) {
        self.task.abort();
        if let Some(server) = self.server.upgrade() {
            let mut state = server.temporary_worlds.state.lock();
            state.pending_worlds.remove(&self.key);
            if self.primary {
                state.domains.remove(&self.domain);
            } else if let Some(domain) = state.domains.get_mut(&self.domain) {
                domain.creating -= 1;
            }
            drop(state);
            server
                .world_operations
                .finish(self.id, Err("temporary world creation cancelled".into()));
        }
    }
}
struct DestroyDomainJob {
    server: Weak<Server>,
    domain: String,
    id: WorldOperationId,
}
impl ServerJob for DestroyDomainJob {
    fn poll(&mut self, _: &mut ServerJobContext) -> JobPoll {
        let Some(server) = self.server.upgrade() else {
            return JobPoll::Finished;
        };
        let creating = server
            .temporary_worlds
            .state
            .lock()
            .domains
            .get(&self.domain)
            .is_some_and(|d| d.creating != 0 || d.removing != 0);
        if creating
            || server
                .get_players()
                .iter()
                .any(|p| p.get_world().domain() == self.domain)
            || server.player_admissions.lock().values().any(|state| {
                matches!(
                    state,
                    PlayerAdmissionState::Relocating | PlayerAdmissionState::Disconnecting
                )
            })
            || server
                .pending_domain_switches
                .lock()
                .iter()
                .any(|s| s.target_domain == self.domain)
        {
            return JobPoll::Pending;
        }
        let worlds = server.worlds.remove_temporary_domain(&self.domain);
        for world in &worlds {
            crate::extension::Events::fire_if(&server.events().world_unload, || {
                crate::extension::events::WorldUnloadEvent {
                    world: world.key.clone(),
                }
            });
        }
        server.scoreboards.remove_temporary(&self.domain);
        server.command_storage.remove_temporary(&self.domain);
        server
            .player_data_storage
            .retire_temporary_domain(&self.domain);
        {
            let mut state = server.temporary_worlds.state.lock();
            state.domains.remove(&self.domain);
            state
                .spawn_tickets
                .retain(|key, _| key.namespace.as_ref() != self.domain);
        }
        let id = self.id;
        let domain = self.domain.clone();
        server.temporary_worlds.cleanup.clone().spawn(async move {
            for world in worlds {
                world.retire_runtime().await;
            }
            server
                .world_operations
                .finish(id, Ok(Identifier::new(domain, "retired")));
        });
        JobPoll::Finished
    }
    fn cancel(&mut self) {
        if let Some(server) = self.server.upgrade() {
            if let Some(domain) = server
                .temporary_worlds
                .state
                .lock()
                .domains
                .get_mut(&self.domain)
            {
                domain.closing = false;
            }
            server
                .world_operations
                .finish(self.id, Err("temporary domain retirement cancelled".into()));
        }
    }
}

#[cfg(test)]
mod clone_tests;
#[cfg(test)]
mod removal_tests;
#[cfg(test)]
mod tests;
