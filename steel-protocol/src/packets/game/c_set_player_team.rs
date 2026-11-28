//! Clientbound scoreboard team packet (`ClientboundSetPlayerTeamPacket`).

use std::io::{Result, Write};

use steel_macros::ClientPacket;
use steel_registry::packets::play::C_SET_PLAYER_TEAM;
use steel_utils::{codec::VarInt, serial::WriteTo};
use text_components::TextComponent;

fn write_string(value: &str, writer: &mut impl Write) -> Result<()> {
    let length = i32::try_from(value.len()).map_err(std::io::Error::other)?;
    VarInt(length).write(writer)?;
    writer.write_all(value.as_bytes())
}

fn write_string_list(values: &[String], writer: &mut impl Write) -> Result<()> {
    let length = i32::try_from(values.len()).map_err(std::io::Error::other)?;
    VarInt(length).write(writer)?;
    for value in values {
        write_string(value, writer)?;
    }
    Ok(())
}

/// Name tag visibility rule for a scoreboard team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum TeamVisibility {
    /// Name tags are always visible.
    #[default]
    Always = 0,
    /// Name tags are never visible.
    Never = 1,
    /// Name tags are hidden from other teams.
    HideForOtherTeams = 2,
    /// Name tags are hidden from own team.
    HideForOwnTeam = 3,
}

/// Entity collision rule for a scoreboard team.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum TeamCollisionRule {
    /// Entities always collide.
    #[default]
    Always = 0,
    /// Entities never collide.
    Never = 1,
    /// Entities only push other teams.
    PushOtherTeams = 2,
    /// Entities only push their own team.
    PushOwnTeam = 3,
}

/// Team parameters sent when creating or updating a scoreboard team.
#[derive(Debug, Clone)]
pub struct TeamParameters {
    /// Team display name.
    pub display_name: TextComponent,
    /// Bitflags: `0x01` = friendly fire, `0x02` = see friendly invisibles.
    pub options: i8,
    /// Name tag visibility rule.
    pub nametag_visibility: TeamVisibility,
    /// Entity collision rule.
    pub collision_rule: TeamCollisionRule,
    /// Vanilla `ChatFormatting` ordinal (`21` = reset).
    pub color: i32,
    /// Member name prefix.
    pub prefix: TextComponent,
    /// Member name suffix.
    pub suffix: TextComponent,
}

impl Default for TeamParameters {
    fn default() -> Self {
        Self {
            display_name: TextComponent::plain(""),
            options: 0x01,
            nametag_visibility: TeamVisibility::Always,
            collision_rule: TeamCollisionRule::Always,
            color: 21,
            prefix: TextComponent::plain(""),
            suffix: TextComponent::plain(""),
        }
    }
}

impl WriteTo for TeamParameters {
    fn write(&self, writer: &mut impl Write) -> Result<()> {
        self.display_name.write(writer)?;
        self.options.write(writer)?;
        VarInt(self.nametag_visibility as i32).write(writer)?;
        VarInt(self.collision_rule as i32).write(writer)?;
        VarInt(self.color).write(writer)?;
        self.prefix.write(writer)?;
        self.suffix.write(writer)
    }
}

/// Operation performed by [`CSetPlayerTeam`].
#[derive(Debug, Clone)]
pub enum TeamAction {
    /// Creates a team with parameters and initial members.
    Add {
        /// Team parameters.
        parameters: TeamParameters,
        /// Initial member names (player usernames or entity UUID strings).
        entities: Vec<String>,
    },
    /// Removes an existing team.
    Remove,
    /// Updates an existing team's parameters.
    Change {
        /// Updated team parameters.
        parameters: TeamParameters,
    },
    /// Adds members to an existing team.
    Join {
        /// Member names to add.
        entities: Vec<String>,
    },
    /// Removes members from an existing team.
    Leave {
        /// Member names to remove.
        entities: Vec<String>,
    },
}

/// Creates, modifies, or removes a client-side scoreboard team.
#[derive(ClientPacket, Debug, Clone)]
#[packet_id(Play = C_SET_PLAYER_TEAM)]
pub struct CSetPlayerTeam {
    /// Unique team name.
    pub name: String,
    /// Team operation.
    pub action: TeamAction,
}

impl WriteTo for CSetPlayerTeam {
    fn write(&self, writer: &mut impl Write) -> Result<()> {
        write_string(&self.name, writer)?;
        match &self.action {
            TeamAction::Add {
                parameters,
                entities,
            } => {
                0_i8.write(writer)?;
                parameters.write(writer)?;
                write_string_list(entities, writer)
            }
            TeamAction::Remove => 1_i8.write(writer),
            TeamAction::Change { parameters } => {
                2_i8.write(writer)?;
                parameters.write(writer)
            }
            TeamAction::Join { entities } => {
                3_i8.write(writer)?;
                write_string_list(entities, writer)
            }
            TeamAction::Leave { entities } => {
                4_i8.write(writer)?;
                write_string_list(entities, writer)
            }
        }
    }
}
