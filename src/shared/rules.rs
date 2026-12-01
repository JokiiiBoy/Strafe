//! Teams and game modes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Team {
    #[default]
    None,
    Red,
    Blue,
}

impl Team {
    pub fn name(self) -> &'static str {
        match self {
            Team::None => "NONE",
            Team::Red => "RED",
            Team::Blue => "BLUE",
        }
    }
    pub fn other(self) -> Team {
        match self {
            Team::Red => Team::Blue,
            Team::Blue => Team::Red,
            Team::None => Team::None,
        }
    }
    pub fn index(self) -> usize {
        match self {
            Team::Blue => 1,
            _ => 0,
        }
    }
    /// sRGB color for HUD and models.
    pub fn color(self) -> [f32; 3] {
        match self {
            Team::Red => [0.95, 0.32, 0.25],
            Team::Blue => [0.3, 0.6, 1.0],
            Team::None => [0.85, 0.85, 0.85],
        }
    }
    pub fn parse(s: &str) -> Option<Team> {
        match s.to_ascii_lowercase().as_str() {
            "red" | "r" => Some(Team::Red),
            "blue" | "b" => Some(Team::Blue),
            "any" | "none" => Some(Team::None),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GameMode {
    /// Free-for-all deathmatch.
    #[default]
    Deathmatch,
    /// Two teams, respawning, first team to the frag limit.
    TeamDeathmatch,
    /// Two teams, no respawns within a round, first to N round wins.
    Rounds,
}

impl GameMode {
    pub const ALL: [GameMode; 3] = [GameMode::Deathmatch, GameMode::TeamDeathmatch, GameMode::Rounds];

    pub fn is_team(self) -> bool {
        self != GameMode::Deathmatch
    }
    pub fn short(self) -> &'static str {
        match self {
            GameMode::Deathmatch => "ffa",
            GameMode::TeamDeathmatch => "tdm",
            GameMode::Rounds => "rounds",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            GameMode::Deathmatch => "Deathmatch",
            GameMode::TeamDeathmatch => "Team Deathmatch",
            GameMode::Rounds => "Team Rounds",
        }
    }
    pub fn parse(s: &str) -> Option<GameMode> {
        match s.to_ascii_lowercase().as_str() {
            "ffa" | "dm" | "deathmatch" => Some(GameMode::Deathmatch),
            "tdm" | "team" | "teamdeathmatch" => Some(GameMode::TeamDeathmatch),
            "rounds" | "round" | "elimination" => Some(GameMode::Rounds),
            _ => None,
        }
    }
}

/// Phase of a round in [`GameMode::Rounds`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RoundPhase {
    /// Not enough players on both teams; respawns are on.
    #[default]
    Warmup,
    /// Round about to start; players can look but not move or shoot.
    Freeze,
    Live,
    /// Round decided; short pause before the next one.
    Ended,
}
