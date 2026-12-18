//! Native game rule registration and its effect on player food exhaustion.
#![cfg(feature = "host")]
#![recursion_limit = "256"]

mod common;

use std::sync::Arc;

use steel_core::{
    command::sender::CommandSender,
    entity::LivingEntity,
    player::food_data::food_constants::{DEFAULT_SATURATION, EXHAUSTION_DROP, MAX_FOOD_LEVEL},
};
use steel_registry::{REGISTRY, vanilla_game_rules::NATURAL_HEALTH_REGENERATION};
use steel_utils::Identifier;

const RULE: Identifier = Identifier::new_static("food_rules", "food_exhaustion");
const ACTION_EXHAUSTION: f32 = 1.0;
const ACCUMULATED_EXHAUSTION: f32 = EXHAUSTION_DROP + ACTION_EXHAUSTION;

#[test]
#[ignore = "requires cargo build --manifest-path extension-example/food-rules/Cargo.toml"]
fn food_exhaustion_can_be_paused_and_resumed_with_a_game_rule() -> Result<(), String> {
    let data = tempfile::tempdir().map_err(|error| error.to_string())?;
    let loaded = common::load_extensions(&[("food_rules", "")], data.path())?;
    let rule = REGISTRY
        .game_rules
        .by_key(&RULE)
        .ok_or("Food Rules did not register its game rule")?;
    let fixture = common::Fixture::new()?;
    let world = &fixture.world;
    assert_eq!(
        world.get_erased_game_rule(rule).downcast_ref::<bool>(),
        Some(&true)
    );

    fixture.runtime.block_on(async {
        let uuid = uuid::Uuid::new_v4();
        let running = common::start(
            world,
            (loaded.extensions, loaded.commands),
            common::grants(uuid, &[])?,
            uuid,
            "FoodTester",
        )
        .await?;
        let player = &running.player;
        let server = &running.server;

        server
            .submit_command(
                CommandSender::Console,
                format!("gamerule {RULE} false"),
                None,
            )
            .map_err(|_| "command queue full")?;
        common::until(player, "food exhaustion disabled", || {
            world.get_erased_game_rule(rule).downcast_ref::<bool>() == Some(&false)
        })
        .await?;

        let actor = Arc::clone(player);
        let injured_health = player.get_max_health() / 2.0;
        let actor_world = Arc::clone(world);
        common::on_tick(server, move || {
            actor.set_health(injured_health);
            {
                let mut food = actor.food_data.lock();
                food.food_level = MAX_FOOD_LEVEL;
                food.saturation_level = DEFAULT_SATURATION;
                food.exhaustion_level = ACCUMULATED_EXHAUSTION;
            }
            actor.cause_food_exhaustion(ACTION_EXHAUSTION);
            assert_eq!(
                actor.food_data.lock().exhaustion_level.to_bits(),
                ACCUMULATED_EXHAUSTION.to_bits()
            );
            assert!(actor_world.set_game_rule(&NATURAL_HEALTH_REGENERATION, true));
            Ok(())
        })
        .await?;

        common::until(
            player,
            "health regeneration with exhaustion disabled",
            || player.get_health() > injured_health,
        )
        .await?;
        {
            let food = player.food_data.lock();
            assert_eq!(
                food.exhaustion_level.to_bits(),
                ACCUMULATED_EXHAUSTION.to_bits()
            );
            assert_eq!(
                food.saturation_level.to_bits(),
                DEFAULT_SATURATION.to_bits()
            );
            assert_eq!(food.food_level, MAX_FOOD_LEVEL);
        }

        assert!(world.set_game_rule(&NATURAL_HEALTH_REGENERATION, false));
        server
            .submit_command(
                CommandSender::Console,
                format!("gamerule {RULE} true"),
                None,
            )
            .map_err(|_| "command queue full")?;
        common::until(player, "exhaustion consuming saturation again", || {
            player.food_data.lock().saturation_level < DEFAULT_SATURATION
        })
        .await?;

        common::stop(running, &loaded.initialized, world).await
    })
}
