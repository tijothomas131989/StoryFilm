//! The story bible: who is in the film and where it happens. It is written
//! once per project and then fixed, so a character looks the same in every
//! shot.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Issue, is_valid_id};

pub const MAX_CHARACTERS: usize = 8;
pub const MAX_SETS: usize = 12;
pub const MAX_LOOK_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoryBible {
    pub characters: Vec<Character>,
    pub sets: Vec<SetDef>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Character {
    pub id: String,
    pub name: String,
    /// How the character looks, in words the image model can use.
    pub look: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetDef {
    pub id: String,
    pub name: String,
    /// How the place looks, in words the image model can use.
    pub look: String,
}

impl StoryBible {
    pub fn character(&self, id: &str) -> Option<&Character> {
        self.characters.iter().find(|c| c.id == id)
    }

    pub fn set(&self, id: &str) -> Option<&SetDef> {
        self.sets.iter().find(|s| s.id == id)
    }

    /// Checks ids, sizes and duplicates. Returns every problem found.
    pub fn validate(&self) -> Result<(), Vec<Issue>> {
        let mut issues = Vec::new();
        if self.sets.is_empty() {
            issues.push(Issue::new("sets", "needs at least one set"));
        }
        if self.characters.len() > MAX_CHARACTERS {
            issues.push(Issue::new(
                "characters",
                format!("at most {MAX_CHARACTERS} characters"),
            ));
        }
        if self.sets.len() > MAX_SETS {
            issues.push(Issue::new("sets", format!("at most {MAX_SETS} sets")));
        }
        let mut seen = BTreeSet::new();
        let entries = self
            .characters
            .iter()
            .map(|c| ("characters", &c.id, &c.name, &c.look))
            .chain(self.sets.iter().map(|s| ("sets", &s.id, &s.name, &s.look)));
        for (list, id, name, look) in entries {
            if !is_valid_id(id) {
                issues.push(Issue::new(
                    list,
                    format!("id \"{id}\" must be lowercase letters, digits or _"),
                ));
            }
            if !seen.insert(id.as_str()) {
                issues.push(Issue::new(list, format!("id \"{id}\" is used twice")));
            }
            if id == "narrator" {
                issues.push(Issue::new(list, "id \"narrator\" is reserved"));
            }
            if name.trim().is_empty() {
                issues.push(Issue::new(list, format!("\"{id}\" has no name")));
            }
            let look_len = look.chars().count();
            if look.trim().is_empty() || look_len > MAX_LOOK_CHARS {
                issues.push(Issue::new(
                    list,
                    format!("\"{id}\" needs a look of 1 to {MAX_LOOK_CHARS} characters"),
                ));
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

    pub(crate) fn sample() -> StoryBible {
        StoryBible {
            characters: vec![Character {
                id: "ammu".into(),
                name: "Ammu".into(),
                look: "girl of ten, two plaits, green skirt".into(),
            }],
            sets: vec![SetDef {
                id: "village_road".into(),
                name: "Village road".into(),
                look: "red mud road between coconut palms".into(),
            }],
        }
    }

    #[test]
    fn good_bible_passes() {
        assert_eq!(sample().validate(), Ok(()));
    }

    #[test]
    fn finds_bad_ids_and_duplicates() {
        let mut b = sample();
        b.sets.push(SetDef {
            id: "ammu".into(),
            name: "x".into(),
            look: "y".into(),
        });
        b.characters[0].id = "Ammu Kutty".into();
        let issues = b.validate().unwrap_err();
        assert_eq!(issues.len(), 1, "{issues:?}");
        assert!(issues[0].message.contains("lowercase"));

        let mut b = sample();
        b.sets[0].id = "ammu".into();
        let issues = b.validate().unwrap_err();
        assert!(issues.iter().any(|i| i.message.contains("used twice")));
    }

    #[test]
    fn rejects_unknown_fields() {
        let json = r#"{"characters":[],"sets":[],"villain":"x"}"#;
        assert!(serde_json::from_str::<StoryBible>(json).is_err());
    }
}
