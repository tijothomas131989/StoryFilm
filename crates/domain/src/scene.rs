//! Scenes: the reader splits a chapter into a few scenes before directing.

use serde::{Deserialize, Serialize};

use crate::Issue;

pub const MAX_SCENES: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneList {
    pub scenes: Vec<Scene>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    /// 1, 2, 3 … in story order.
    pub number: u32,
    pub title: String,
    pub summary: String,
    /// The part of the chapter this scene covers, word for word.
    pub text: String,
}

impl SceneList {
    pub fn validate(&self) -> Result<(), Vec<Issue>> {
        let mut issues = Vec::new();
        if self.scenes.is_empty() || self.scenes.len() > MAX_SCENES {
            issues.push(Issue::new(
                "scenes",
                format!("needs 1 to {MAX_SCENES} scenes"),
            ));
        }
        for (i, s) in self.scenes.iter().enumerate() {
            let want = i as u32 + 1;
            if s.number != want {
                issues.push(Issue::new(
                    "scenes",
                    format!("scene {} should be numbered {want}", s.number),
                ));
            }
            if s.text.trim().is_empty() {
                issues.push(Issue::new("scenes", format!("scene {want} has no text")));
            }
        }
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(n: u32) -> Scene {
        Scene {
            number: n,
            title: "t".into(),
            summary: "s".into(),
            text: "x".into(),
        }
    }

    #[test]
    fn numbering_must_run_from_one() {
        let ok = SceneList {
            scenes: vec![scene(1), scene(2)],
        };
        assert_eq!(ok.validate(), Ok(()));
        let bad = SceneList {
            scenes: vec![scene(1), scene(3)],
        };
        assert!(bad.validate().is_err());
        assert!(SceneList { scenes: vec![] }.validate().is_err());
    }
}
