//! StoryFilm's core: the types every other crate agrees on, and the rules
//! that keep them valid. This crate does no I/O (no files, no network, no
//! clocks), so everything here is easy to test.

pub mod bible;
pub mod issue;
pub mod language;
pub mod models;
pub mod project;
pub mod scene;
pub mod shotscript;

pub use bible::{Character, SetDef, StoryBible};
pub use issue::{Issue, issues_to_text, parse_json};
pub use language::Language;
pub use project::{MAX_FILM_MS, Progress, Project, Source, Step, VideoSettings};
pub use scene::{Scene, SceneList};
pub use shotscript::{
    CameraMove, CastInShot, Focus, Framing, Line, Mood, NARRATOR, Pose, ScriptContext, Shot,
    ShotCamera, ShotScript, ShotScriptError, StagePosition, TimeOfDay, Weather,
};

/// True for ids like `village_road` or `ammu2`: lowercase ASCII letters,
/// digits and `_`, starting with a letter, at most 32 characters.
pub fn is_valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() => {}
        _ => return false,
    }
    id.len() <= 32 && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::is_valid_id;

    #[test]
    fn ids() {
        assert!(is_valid_id("ammu"));
        assert!(is_valid_id("village_road_2"));
        assert!(!is_valid_id(""));
        assert!(!is_valid_id("2road"));
        assert!(!is_valid_id("Village"));
        assert!(!is_valid_id("road-1"));
        assert!(!is_valid_id(&"a".repeat(33)));
    }
}
