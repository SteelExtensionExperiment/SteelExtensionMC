//! Admission of ephemeral server-controlled players into actual loaded worlds.
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use glam::DVec3;
use rustc_hash::FxHashMap;
use serde::Deserialize;
use uuid::Uuid;

use steel_registry::game_profile::{GameProfile, ProfileProperty};
use steel_utils::{ChunkPos, Identifier, locks::SyncMutex};

use super::Server;
use crate::{
    entity::next_entity_id,
    player::{
        ClientInformation, Player, PlayerConnection, PlayerSession, ResetReason,
        connection::ServerControlledConnection, lookup_online_profile,
    },
};

const MOJANG_SESSION_PROFILE_URL: &str = "https://sessionserver.mojang.com/session/minecraft/profile";
const SKIN_FETCH_TIMEOUT: Duration = Duration::from_secs(5);

static BOT_SKIN_CACHE: LazyLock<SyncMutex<FxHashMap<String, Vec<ProfileProperty>>>> =
    LazyLock::new(|| SyncMutex::new(FxHashMap::default()));

#[derive(Deserialize)]
struct SessionProfileResponse {
    #[serde(default)]
    properties: Vec<SessionProperty>,
}

#[derive(Deserialize)]
struct SessionProperty {
    name: String,
    value: String,
    signature: Option<String>,
}

fn spawn_mojang_skin_fetch(name: String, profile_server: Option<String>) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let key = name.to_ascii_lowercase();
    handle.spawn(async move {
        let Ok(client) = reqwest::Client::builder()
            .timeout(SKIN_FETCH_TIMEOUT)
            .build()
        else {
            return;
        };
        let Ok(known) = lookup_online_profile(&client, profile_server.as_deref(), &name).await
        else {
            return;
        };
        let url = format!(
            "{MOJANG_SESSION_PROFILE_URL}/{}?unsigned=false",
            known.uuid().simple()
        );
        let Ok(response) = client.get(url).send().await else {
            return;
        };
        if !response.status().is_success() {
            return;
        }
        let Ok(body) = response.json::<SessionProfileResponse>().await else {
            return;
        };
        let props: Vec<ProfileProperty> = body
            .properties
            .into_iter()
            .filter_map(|p| ProfileProperty::new(p.name, p.value, p.signature).ok())
            .collect();
        if !props.is_empty() {
            BOT_SKIN_CACHE.lock().insert(key, props);
        }
    });
}
impl Server {
    /// Spawns an ephemeral player bot at a prepared position in a temporary domain.
    /// Bots do not consume client connection slots. Call from a server tick callback
    /// or job, outside world worker execution.
    pub fn spawn_bot(
        self: &Arc<Self>,
        key: &Identifier,
        name: &str,
        position: DVec3,
    ) -> Result<Arc<Player>, String> {
        let world = self.worlds.get(key).ok_or("bot world is not loaded")?;
        if self.temporary_worlds.is_closing(world.domain()) {
            return Err("bot world domain is closing".into());
        }
        if !position.is_finite()
            || !world.is_in_valid_bounds(steel_utils::BlockPos::new(
                position.x.floor() as i32,
                position.y.floor() as i32,
                position.z.floor() as i32,
            ))
        {
            return Err("invalid bot position".into());
        }
        let chunk = ChunkPos::new(
            (position.x.floor() as i32) >> 4,
            (position.z.floor() as i32) >> 4,
        );
        if world.chunk_map.with_full_chunk(chunk, |_| ()).is_none() {
            return Err("bot spawn chunk is not loaded".into());
        }
        let online_players = self.get_players();
        if online_players.iter().any(|player| {
            player.is_server_controlled() && player.gameprofile.name().eq_ignore_ascii_case(name)
        }) {
            return Err("bot name is already in use".into());
        }
        let skin_properties = online_players
            .iter()
            .find(|player| {
                !player.is_server_controlled()
                    && player.gameprofile.name().eq_ignore_ascii_case(name)
                    && !player.gameprofile.properties().is_empty()
            })
            .map(|player| player.gameprofile.properties().to_vec())
            .or_else(|| {
                let key = name.to_ascii_lowercase();
                BOT_SKIN_CACHE.lock().get(&key).cloned()
            })
            .unwrap_or_else(|| {
                spawn_mojang_skin_fetch(name.to_owned(), self.config.profile_server.clone());
                Vec::new()
            });
        let profile = GameProfile::new(Uuid::new_v4(), name.to_owned(), skin_properties)
            .map_err(|e| e.to_string())?;
        let uuid = profile.id();
        let reservation = self
            .try_reserve_player_join(uuid)
            .ok_or("bot UUID admission failed")?;
        let player = Player::new(
            profile,
            Arc::new(PlayerConnection::Other(Box::new(
                ServerControlledConnection::default(),
            ))),
            Arc::new(PlayerSession::new(
                self.config.chat_spam_threshold_seconds,
                self.config.command_spam_threshold_seconds,
                ClientInformation::default(),
            )),
            Arc::clone(&world),
            Arc::downgrade(self),
            Arc::clone(&self.config),
            next_entity_id(),
        );
        if !player.session.bind_initial_player(&player) {
            return Err("bot session admission failed".into());
        }
        self.admit_reserved_player(Arc::clone(&player))
            .map_err(|e| format!("bot admission failed: {e:?}"))?;
        drop(reservation);
        self.apply_cached_or_default_permission_state(&player);
        player.reset_for_initial_join();
        self.sync_tab_list(&player);
        if !player.spawn(position, (0.0, 0.0), ResetReason::InitialJoin) {
            self.queue_player_disconnect(Arc::clone(&player));
            return Err("bot world admission failed".into());
        }
        let _ = player.mark_joined_world();
        player.set_client_loaded(true);
        Ok(player)
    }
    /// Uses the normal disconnect lifecycle to remove an owned bot and its tab entry.
    pub fn despawn_bot(&self, player: &Arc<Player>) -> Result<(), String> {
        if !player.is_server_controlled() {
            return Err("player is not server controlled".into());
        }
        player.disconnect("Bot removed");
        self.queue_player_disconnect(Arc::clone(player));
        Ok(())
    }
}
