use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    MAX_COMMENT_SIZE, MAX_TEXT_SIZE,
    event::{BattleInfo, Outcome},
    report::truncate,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    /// Random, for each comment (a comment sent twice is stored once)
    pub id: Uuid,
    /// Game version
    pub version: String,
    /// Operating system (like `linux`, `windows`)
    pub os: String,
    /// CPU architecture (like `x86_64`)
    pub arch: String,
    pub sent_at: DateTime<Utc>,
    pub text: String,
    /// Battle commented (last played one), if any
    pub battle: Option<CommentedBattle>,
}

/// Battle a comment is about
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentedBattle {
    pub info: BattleInfo,
    /// How the battle gui exited (none: still running)
    pub outcome: Option<Outcome>,
}

impl Comment {
    /// New comment about `battle` (if any), of this game build
    pub fn new(version: &str, text: &str, battle: Option<CommentedBattle>) -> Self {
        Self {
            id: Uuid::new_v4(),
            version: version.to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            sent_at: Utc::now(),
            text: text.trim().to_string(),
            battle,
        }
    }

    /// Same comment, with its sizes kept under the limits accepted by the server
    pub fn bounded(mut self) -> Self {
        truncate(&mut self.text, MAX_COMMENT_SIZE);
        if let Some(battle) = &mut self.battle {
            let info = &mut battle.info;
            for text in [
                &mut info.mod_name,
                &mut info.battle,
                &mut info.scenario,
                &mut info.map,
            ] {
                truncate(text, MAX_TEXT_SIZE);
            }
            if let Some(Outcome::Failed { status }) = &mut battle.outcome {
                truncate(status, MAX_TEXT_SIZE);
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Mode;

    fn battle() -> CommentedBattle {
        CommentedBattle {
            info: BattleInfo {
                mode: Mode::Solo,
                mod_name: "mod1".into(),
                battle: "battle1".into(),
                scenario: "scenario1".into(),
                map: "map1".into(),
            },
            outcome: Some(Outcome::Aborted),
        }
    }

    #[test]
    fn new_comment_text_is_trimmed() {
        let comment = Comment::new("1.0.0", "  great \n", None);

        assert_eq!(comment.text, "great");
    }

    #[test]
    fn bounded_truncates_texts() {
        let mut battle = battle();
        battle.info.map = "m".repeat(MAX_TEXT_SIZE + 1);
        let comment = Comment::new("1.0.0", &"x".repeat(MAX_COMMENT_SIZE + 1), Some(battle));

        let bounded = comment.bounded();

        assert_eq!(bounded.text.len(), MAX_COMMENT_SIZE);
        assert_eq!(bounded.battle.unwrap().info.map.len(), MAX_TEXT_SIZE);
    }

    #[test]
    fn json_round_trip() {
        let comment = Comment::new("1.0.0", "nice", Some(battle()));

        let json = serde_json::to_string(&comment).unwrap();

        assert_eq!(serde_json::from_str::<Comment>(&json).unwrap(), comment);
    }
}
