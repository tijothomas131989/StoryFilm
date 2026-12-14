//! Short role prompts. Every prompt has the same shape:
//!
//! ```text
//! ROLE: director
//! <instructions>
//! INPUT:
//! {json}
//! ```
//!
//! The input is always JSON and always last. When an answer was wrong, the
//! input gets a `fix` field with the old answer and the problems.

use serde_json::{Value, json};
use storyfilm_domain::shotscript::{
    MAX_CAST_PER_SHOT, MAX_LINE_CHARS, MAX_SHOT_SECONDS, MAX_SHOTS, MIN_SHOT_SECONDS,
};
use storyfilm_domain::{
    CameraMove, Framing, Issue, Language, Mood, Pose, StagePosition, TimeOfDay, Weather,
};

use crate::ports::Role;

/// The marker before the JSON input.
pub const INPUT_MARKER: &str = "\nINPUT:\n";

fn instructions(role: Role) -> &'static str {
    match role {
        Role::Reader => {
            "You split a story chapter into scenes. A scene is one place and \
             one stretch of time. Copy each scene's text word for word.\n\
             Answer with JSON only: {\"scenes\": [{\"number\": 1, \"title\": \"…\", \
             \"summary\": \"…\", \"text\": \"…\"}]}"
        }
        Role::StoryKeeper => {
            "You write the story bible: every character and every place, with \
             a short look that stays the same for the whole film. Names are in \
             the story's language. Every look is in English (a picture model \
             reads it): age, clothes, colours, surroundings. Ids are lowercase \
             English letters, digits or _.\n\
             Answer with JSON only: {\"characters\": [{\"id\": \"…\", \"name\": \"…\", \
             \"look\": \"…\"}], \"sets\": [{\"id\": \"…\", \"name\": \"…\", \"look\": \"…\"}]}"
        }
        Role::Director => {
            "You direct a short narrated picture film. Write the shot script \
             for all scenes. Use only sets and characters from the bible and \
             only words from the allowed lists. Every line is in the given \
             language. \"seconds\" is how long a shot stays on screen \
             (1.5 to 12); give a line enough time to be read aloud. If there \
             is a fix field, correct those problems.\n\
             Answer with JSON only, version 1: {\"version\": 1, \"shots\": [{\"shot\": 1, \
             \"scene\": 1, \"set\": \"…\", \"time\": \"…\", \"weather\": \"…\", \
             \"cast\": [{\"id\": \"…\", \"pose\": \"…\", \"from\": \"…\", \"mood\": \"…\"}], \
             \"camera\": {\"move\": \"…\", \"framing\": \"…\"}, \"seconds\": 4.5, \
             \"line\": {\"speaker\": \"narrator\", \"lang\": \"…\", \"text\": \"…\"}}]}"
        }
    }
}

/// Builds the full prompt for one call.
pub fn build(role: Role, input: &Value) -> String {
    format!(
        "ROLE: {}\n{}{}{}",
        role.id(),
        instructions(role),
        INPUT_MARKER,
        serde_json::to_string(input).expect("JSON values always serialize")
    )
}

/// Reads the JSON input back out of a prompt. Fake models use this.
pub fn input_of(prompt: &str) -> Option<Value> {
    let (_, json) = prompt.rsplit_once(INPUT_MARKER)?;
    serde_json::from_str(json).ok()
}

/// Adds the old answer and its problems to the input, for a retry.
pub fn with_fix(input: &Value, previous_answer: &str, issues: &[Issue]) -> Value {
    let mut v = input.clone();
    v["fix"] = json!({
        "previous_answer": previous_answer,
        "problems": issues.iter().map(ToString::to_string).collect::<Vec<_>>(),
    });
    v
}

/// The fixed word lists and limits, for the director's input.
pub fn allowed_words(language: Language) -> Value {
    fn words<T: Copy>(all: &[T], word: fn(T) -> &'static str) -> Vec<&'static str> {
        all.iter().map(|&w| word(w)).collect()
    }
    json!({
        "language": language.code(),
        "time": words(TimeOfDay::ALL, TimeOfDay::word),
        "weather": words(Weather::ALL, Weather::word),
        "pose": words(Pose::ALL, Pose::word),
        "from": words(StagePosition::ALL, StagePosition::word),
        "mood": words(Mood::ALL, Mood::word),
        "camera_move": words(CameraMove::ALL, CameraMove::word),
        "framing": words(Framing::ALL, Framing::word),
        "max_shots": MAX_SHOTS,
        "max_cast_per_shot": MAX_CAST_PER_SHOT,
        "max_line_chars": MAX_LINE_CHARS,
        "seconds": [MIN_SHOT_SECONDS, MAX_SHOT_SECONDS],
    })
}

/// Models often wrap JSON in a ```json fence or add a sentence around it.
/// Returns just the JSON object.
pub fn extract_json(answer: &str) -> &str {
    let t = answer.trim();
    match (t.find('{'), t.rfind('}')) {
        (Some(a), Some(b)) if a < b => &t[a..=b],
        _ => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_round_trips_through_the_prompt() {
        let input = json!({"text": "INPUT:\nnot a marker", "n": 1});
        let p = build(Role::Director, &input);
        assert!(p.starts_with("ROLE: director\n"));
        assert_eq!(input_of(&p).unwrap(), input);
    }

    #[test]
    fn fix_carries_the_problems() {
        let v = with_fix(
            &json!({"a": 1}),
            "{bad}",
            &[Issue::in_shot(2, "set", "unknown")],
        );
        assert_eq!(v["fix"]["problems"][0], "shot 2, set: unknown");
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn strips_fences() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("Here: {\"a\":{}} ok"), "{\"a\":{}}");
        assert_eq!(extract_json("nothing"), "nothing");
    }

    #[test]
    fn allowed_words_lists_moves() {
        let v = allowed_words(Language::Hindi);
        assert_eq!(v["language"], "hi");
        assert!(
            v["camera_move"]
                .as_array()
                .unwrap()
                .contains(&json!("slow_push"))
        );
    }
}
