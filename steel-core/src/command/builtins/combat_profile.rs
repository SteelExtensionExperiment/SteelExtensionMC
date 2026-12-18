//! Operator command for inspecting, switching, resetting, and tuning per-player [`CombatProfile`]s.

use std::{slice, sync::Arc};

use steel_utils::{Identifier, translations};
use text_components::TextComponent;

use super::super::{
    brigadier::{ArgumentType, CommandNodeBuilder, CommandSyntaxError},
    execution::{
        CommandSource, SteelArgumentType, SteelCommandContext, SteelCommandRuntime, argument,
        literal,
    },
    registration::CommandRegistration,
};
use crate::combat::{CombatProfile, CombatStyle};
use crate::player::Player;

const MIN_FRICTION: f64 = 0.01;
const MAX_FRICTION: f64 = 100.0;
const MAX_KNOCKBACK_VALUE: f64 = 10.0;
const MAX_SLOWDOWN_FACTOR: f64 = 2.0;
const MAX_NO_DAMAGE_TICKS: i32 = 200;

pub(super) fn registration() -> CommandRegistration<CommandSource> {
    CommandRegistration::new(Identifier::from_steel("combatprofile"), |_| command())
}

fn command() -> CommandNodeBuilder<CommandSource, SteelCommandRuntime> {
    literal("combatprofile")
        .then(
            literal("get").executes(get_own_profile).then(
                argument("targets", SteelArgumentType::players()).executes(get_target_profiles),
            ),
        )
        .then(
            literal("set")
                .then(literal("classic").executes(set_own_classic).then(
                    argument("targets", SteelArgumentType::players()).executes(set_targets_classic),
                ))
                .then(literal("modern").executes(set_own_modern).then(
                    argument("targets", SteelArgumentType::players()).executes(set_targets_modern),
                )),
        )
        .then(literal("reset").executes(reset_own_profile).then(
            argument("targets", SteelArgumentType::players()).executes(reset_target_profiles),
        ))
        .then(literal("edit").then(edit_target_branch()))
}

fn edit_target_branch() -> CommandNodeBuilder<CommandSource, SteelCommandRuntime> {
    argument("targets", SteelArgumentType::players())
        .then(
            literal("style")
                .then(literal("classic").executes(|ctx| {
                    edit_targets(ctx, "style", |p| p.style = CombatStyle::Classic, "classic")
                }))
                .then(literal("modern").executes(|ctx| {
                    edit_targets(ctx, "style", |p| p.style = CombatStyle::Modern, "modern")
                })),
        )
        .then(double_edit_branch(
            "friction",
            MIN_FRICTION,
            MAX_FRICTION,
            |p, v| p.knockback.friction = v,
        ))
        .then(double_edit_branch(
            "horizontal",
            0.0,
            MAX_KNOCKBACK_VALUE,
            |p, v| p.knockback.horizontal = v,
        ))
        .then(double_edit_branch(
            "vertical",
            0.0,
            MAX_KNOCKBACK_VALUE,
            |p, v| p.knockback.vertical = v,
        ))
        .then(double_edit_branch(
            "vertical_limit",
            0.0,
            MAX_KNOCKBACK_VALUE,
            |p, v| p.knockback.vertical_limit = v,
        ))
        .then(double_edit_branch(
            "extra_horizontal",
            0.0,
            MAX_KNOCKBACK_VALUE,
            |p, v| p.knockback.extra_horizontal = v,
        ))
        .then(double_edit_branch(
            "extra_vertical",
            0.0,
            MAX_KNOCKBACK_VALUE,
            |p, v| p.knockback.extra_vertical = v,
        ))
        .then(bool_edit_branch("air_vertical_kb", |p, v| {
            p.knockback.air_vertical_kb = v;
        }))
        .then(double_edit_branch(
            "velocity_inheritance",
            0.0,
            1.0,
            |p, v| p.knockback.velocity_inheritance = v,
        ))
        .then(double_edit_branch(
            "attacker_slowdown_factor",
            0.0,
            MAX_SLOWDOWN_FACTOR,
            |p, v| p.knockback.attacker_slowdown_factor = v,
        ))
        .then(bool_edit_branch("sync_attacker_slowdown", |p, v| {
            p.knockback.sync_attacker_slowdown = v;
        }))
        .then(bool_edit_branch("require_sprint_reset", |p, v| {
            p.knockback.require_sprint_reset = v;
        }))
        .then(literal("max_no_damage_ticks").then(
            argument("value", ArgumentType::integer(0, MAX_NO_DAMAGE_TICKS)).executes(|ctx| {
                let value = ctx.integer("value")?;
                edit_targets(
                    ctx,
                    "max_no_damage_ticks",
                    |p| p.max_no_damage_ticks = value,
                    &value.to_string(),
                )
            }),
        ))
        .then(bool_edit_branch("disable_collision", |p, v| {
            p.disable_collision = v;
        }))
        .then(bool_edit_branch("auto_sword_blocking", |p, v| {
            p.auto_sword_blocking = v;
        }))
        .then(bool_edit_branch("classic_hitbox_margin", |p, v| {
            p.classic_hitbox_margin = v;
        }))
        .then(bool_edit_branch("legacy_regen", |p, v| {
            p.legacy_regen = v;
        }))
        .then(bool_edit_branch("legacy_combat_damage", |p, v| {
            p.legacy_combat_damage = v;
        }))
}

fn double_edit_branch(
    field: &'static str,
    min: f64,
    max: f64,
    apply: fn(&mut CombatProfile, f64),
) -> CommandNodeBuilder<CommandSource, SteelCommandRuntime> {
    literal(field).then(
        argument("value", ArgumentType::double(min, max)).executes(move |ctx| {
            let value = ctx.double("value")?;
            if !value.is_finite() {
                return Err(CommandSyntaxError::dynamic(format!(
                    "Value for '{field}' must be finite"
                )));
            }
            edit_targets(ctx, field, |p| apply(p, value), &format!("{value:.4}"))
        }),
    )
}

fn bool_edit_branch(
    field: &'static str,
    apply: fn(&mut CombatProfile, bool),
) -> CommandNodeBuilder<CommandSource, SteelCommandRuntime> {
    literal(field).then(
        argument("value", ArgumentType::bool()).executes(move |ctx| {
            let value = ctx.boolean("value")?;
            edit_targets(ctx, field, |p| apply(p, value), &value.to_string())
        }),
    )
}

fn source_player(
    context: &SteelCommandContext<CommandSource>,
) -> Result<&Arc<Player>, CommandSyntaxError> {
    context.source().player().ok_or_else(|| {
        CommandSyntaxError::dynamic(TextComponent::from(
            &translations::PERMISSIONS_REQUIRES_PLAYER,
        ))
    })
}

fn style_name(style: CombatStyle) -> &'static str {
    match style {
        CombatStyle::Modern => "modern",
        CombatStyle::Classic => "classic",
    }
}

fn format_profile_summary(player_name: &str, profile: &CombatProfile) -> String {
    let kb = &profile.knockback;
    format!(
        "CombatProfile for '{player_name}': style={}, kb(friction={:.3}, h={:.3}, v={:.3}, v_limit={:.4}, extra_h={:.3}, extra_v={:.3}, air_v={}, vel_inherit={:.2}, slowdown={:.2}, sync_slowdown={}, sprint_reset={}), max_no_damage_ticks={}, disable_collision={}, auto_sword_blocking={}, classic_hitbox_margin={}, legacy_regen={}, legacy_combat_damage={}",
        style_name(profile.style),
        kb.friction,
        kb.horizontal,
        kb.vertical,
        kb.vertical_limit,
        kb.extra_horizontal,
        kb.extra_vertical,
        kb.air_vertical_kb,
        kb.velocity_inheritance,
        kb.attacker_slowdown_factor,
        kb.sync_attacker_slowdown,
        kb.require_sprint_reset,
        profile.max_no_damage_ticks,
        profile.disable_collision,
        profile.auto_sword_blocking,
        profile.classic_hitbox_margin,
        profile.legacy_regen,
        profile.legacy_combat_damage,
    )
}

fn get_own_profile(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let player = source_player(context)?;
    send_profiles(context.source(), slice::from_ref(player))
}

fn get_target_profiles(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let targets = context.players("targets")?;
    send_profiles(context.source(), &targets)
}

fn send_profiles(
    source: &CommandSource,
    targets: &[Arc<Player>],
) -> Result<i32, CommandSyntaxError> {
    for target in targets {
        let profile = target.combat_profile();
        let message = format_profile_summary(target.gameprofile.name(), &profile);
        source.send_success(&TextComponent::plain(message), false);
    }
    i32::try_from(targets.len())
        .map_err(|_| CommandSyntaxError::dynamic("Target count exceeds the command result range"))
}

fn set_own_classic(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let player = source_player(context)?;
    set_style_for_targets(
        context.source(),
        slice::from_ref(player),
        CombatStyle::Classic,
    )
}

fn set_targets_classic(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let targets = context.players("targets")?;
    set_style_for_targets(context.source(), &targets, CombatStyle::Classic)
}

fn set_own_modern(context: &SteelCommandContext<CommandSource>) -> Result<i32, CommandSyntaxError> {
    let player = source_player(context)?;
    set_style_for_targets(
        context.source(),
        slice::from_ref(player),
        CombatStyle::Modern,
    )
}

fn set_targets_modern(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let targets = context.players("targets")?;
    set_style_for_targets(context.source(), &targets, CombatStyle::Modern)
}

fn set_style_for_targets(
    source: &CommandSource,
    targets: &[Arc<Player>],
    style: CombatStyle,
) -> Result<i32, CommandSyntaxError> {
    let profile = source.server().config.combat.profile_for(style);
    for target in targets {
        target.set_combat_profile(profile);
    }
    let summary = match targets {
        [single] => format!(
            "Set combat profile of '{}' to {}",
            single.gameprofile.name(),
            style_name(style)
        ),
        many => format!(
            "Set combat profile of {} players to {}",
            many.len(),
            style_name(style)
        ),
    };
    source.send_success(&TextComponent::plain(summary), true);
    i32::try_from(targets.len())
        .map_err(|_| CommandSyntaxError::dynamic("Target count exceeds the command result range"))
}

fn reset_own_profile(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let player = source_player(context)?;
    reset_for_targets(context.source(), slice::from_ref(player))
}

fn reset_target_profiles(
    context: &SteelCommandContext<CommandSource>,
) -> Result<i32, CommandSyntaxError> {
    let targets = context.players("targets")?;
    reset_for_targets(context.source(), &targets)
}

fn reset_for_targets(
    source: &CommandSource,
    targets: &[Arc<Player>],
) -> Result<i32, CommandSyntaxError> {
    for target in targets {
        target.reset_combat_profile();
    }
    let summary = match targets {
        [single] => format!(
            "Reset combat profile of '{}' to server default",
            single.gameprofile.name()
        ),
        many => format!(
            "Reset combat profile of {} players to server default",
            many.len()
        ),
    };
    source.send_success(&TextComponent::plain(summary), true);
    i32::try_from(targets.len())
        .map_err(|_| CommandSyntaxError::dynamic("Target count exceeds the command result range"))
}

fn edit_targets(
    context: &SteelCommandContext<CommandSource>,
    field: &str,
    mutate: impl Fn(&mut CombatProfile),
    rendered_value: &str,
) -> Result<i32, CommandSyntaxError> {
    let targets = context.players("targets")?;
    for target in &targets {
        let mut profile = target.combat_profile();
        mutate(&mut profile);
        target.set_combat_profile(profile);
    }
    let summary = match targets.as_slice() {
        [single] => format!(
            "Updated combat profile field '{field}' of '{}' to {rendered_value}",
            single.gameprofile.name()
        ),
        many => format!(
            "Updated combat profile field '{field}' of {} players to {rendered_value}",
            many.len()
        ),
    };
    context
        .source()
        .send_success(&TextComponent::plain(summary), true);
    i32::try_from(targets.len())
        .map_err(|_| CommandSyntaxError::dynamic("Target count exceeds the command result range"))
}

#[cfg(test)]
mod tests {
    use super::super::create_dispatcher;
    use super::{MAX_FRICTION, MAX_KNOCKBACK_VALUE, MAX_NO_DAMAGE_TICKS, MIN_FRICTION};
    use crate::command::{
        brigadier::{ArgumentType, CommandDispatcher, NodeId},
        execution::{CommandSource, SteelArgumentType, SteelCommandRuntime},
    };
    use steel_registry::init_vanilla_registry;

    type Dispatcher = CommandDispatcher<CommandSource, SteelCommandRuntime>;

    fn child(dispatcher: &Dispatcher, parent: NodeId, name: &str) -> NodeId {
        let Some(children) = dispatcher.children(parent) else {
            panic!("parent node should exist");
        };
        let Some(child) = children.iter().copied().find(|child| {
            dispatcher
                .node(*child)
                .is_some_and(|node| node.name() == name)
        }) else {
            panic!("child '{name}' should exist");
        };
        child
    }

    #[test]
    fn combatprofile_graph_registers_get_set_reset_and_edit_branches() {
        init_vanilla_registry();
        let Ok(dispatcher) = create_dispatcher() else {
            panic!("built-in commands should register");
        };

        let root = child(&dispatcher, dispatcher.root(), "combatprofile");

        let get = child(&dispatcher, root, "get");
        assert!(dispatcher.node(get).is_some_and(|n| n.is_executable()));
        let get_targets = child(&dispatcher, get, "targets");
        assert_eq!(
            dispatcher.node(get_targets).and_then(|n| n.argument_type()),
            Some(&SteelArgumentType::players())
        );

        let set = child(&dispatcher, root, "set");
        for style in ["classic", "modern"] {
            let style_node = child(&dispatcher, set, style);
            assert!(
                dispatcher
                    .node(style_node)
                    .is_some_and(|n| n.is_executable())
            );
            let targets = child(&dispatcher, style_node, "targets");
            assert!(dispatcher.node(targets).is_some_and(|n| n.is_executable()));
        }

        let reset = child(&dispatcher, root, "reset");
        assert!(dispatcher.node(reset).is_some_and(|n| n.is_executable()));
        let reset_targets = child(&dispatcher, reset, "targets");
        assert!(
            dispatcher
                .node(reset_targets)
                .is_some_and(|n| n.is_executable())
        );

        let edit = child(&dispatcher, root, "edit");
        let edit_targets = child(&dispatcher, edit, "targets");

        let friction_val = child(
            &dispatcher,
            child(&dispatcher, edit_targets, "friction"),
            "value",
        );
        assert_eq!(
            dispatcher
                .node(friction_val)
                .and_then(|n| n.argument_type()),
            Some(&SteelArgumentType::from(ArgumentType::double(
                MIN_FRICTION,
                MAX_FRICTION,
            )))
        );

        let horizontal_val = child(
            &dispatcher,
            child(&dispatcher, edit_targets, "horizontal"),
            "value",
        );
        assert_eq!(
            dispatcher
                .node(horizontal_val)
                .and_then(|n| n.argument_type()),
            Some(&SteelArgumentType::from(ArgumentType::double(
                0.0,
                MAX_KNOCKBACK_VALUE,
            )))
        );

        let ndt_val = child(
            &dispatcher,
            child(&dispatcher, edit_targets, "max_no_damage_ticks"),
            "value",
        );
        assert_eq!(
            dispatcher.node(ndt_val).and_then(|n| n.argument_type()),
            Some(&SteelArgumentType::from(ArgumentType::integer(
                0,
                MAX_NO_DAMAGE_TICKS,
            )))
        );

        let sword_block_val = child(
            &dispatcher,
            child(&dispatcher, edit_targets, "auto_sword_blocking"),
            "value",
        );
        assert_eq!(
            dispatcher
                .node(sword_block_val)
                .and_then(|n| n.argument_type()),
            Some(&SteelArgumentType::from(ArgumentType::bool()))
        );
    }
}
