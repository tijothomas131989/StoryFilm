//! The shot script: the contract between the AI director and the engine.
//!
//! It is JSON with a `version` number. Parsing is strict: unknown fields
//! and unknown words (camera moves, poses, moods …) are errors, and errors
//! say exactly where they are, so the model can be asked to fix them.
//!
//! Version 1 example:
//!
//! ```json
//! {"version": 1, "shots": [
//!   {"shot": 1, "scene": 1, "set": "village_road", "time": "evening",
//!    "weather": "rain",
//!    "cast": [{"id": "ammu", "pose": "walk", "from": "left", "mood": "worried"}],
//!    "camera": {"move": "slow_push", "framing": "wide"}, "seconds": 4.5,
//!    "line": {"speaker": "narrator", "lang": "ml", "text": "…"}}
//! ]}
//! ```

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{Issue, Language, StoryBible};

/// The newest shot script version this build understands.
pub const SHOT_SCRIPT_VERSION: u32 = 1;
/// Older versions this build still reads. Empty until version 2 exists.
pub const SUPPORTED_VERSIONS: &[u32] = &[1];

pub const MAX_SHOTS: usize = 40;
pub const MAX_CAST_PER_SHOT: usize = 4;
/// One spoken line must fit one shot and one caption.
pub const MAX_LINE_CHARS: usize = 280;
/// Speaker id for the storyteller's voice.
pub const NARRATOR: &str = "narrator";
/// Shortest and longest shot the director may ask for ("seconds").
pub const MIN_SHOT_SECONDS: f64 = 1.5;
pub const MAX_SHOT_SECONDS: f64 = 12.0;
/// Shot length when the script gives none.
pub const DEFAULT_SHOT_MS: u32 = 4_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShotScript {
    pub version: u32,
    pub shots: Vec<Shot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    /// 1, 2, 3 … in film order.
    pub shot: u32,
    /// Which scene (from the reader's scene list) this shot belongs to.
    pub scene: u32,
    /// A set id from the story bible.
    pub set: String,
    pub time: TimeOfDay,
    pub weather: Weather,
    #[serde(default)]
    pub cast: Vec<CastInShot>,
    pub camera: ShotCamera,
    /// How long the shot lasts, in milliseconds; "seconds" in the JSON
    /// (like 4.5). Narration may make a shot longer, never shorter. None:
    /// [`DEFAULT_SHOT_MS`].
    #[serde(
        default,
        rename = "seconds",
        with = "seconds_field",
        skip_serializing_if = "Option::is_none"
    )]
    pub duration_ms: Option<u32>,
    /// What is said over this shot. A shot without a line is silent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Line>,
}

impl Shot {
    /// How long the shot lasts by the script (before narration).
    pub fn script_ms(&self) -> u32 {
        self.duration_ms.unwrap_or(DEFAULT_SHOT_MS)
    }
}

/// "seconds": 4.5 in the JSON, 4500 milliseconds in Rust.
mod seconds_field {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(ms: &Option<u32>, s: S) -> Result<S::Ok, S::Error> {
        match ms {
            Some(ms) => s.serialize_f64(f64::from(*ms) / 1000.0),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
        let Some(secs) = Option::<f64>::deserialize(d)? else {
            return Ok(None);
        };
        if !secs.is_finite() || !(0.0..=3600.0).contains(&secs) {
            return Err(serde::de::Error::custom(
                "seconds must be a number like 4.5",
            ));
        }
        Ok(Some((secs * 1000.0).round() as u32))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CastInShot {
    /// A character id from the story bible.
    pub id: String,
    pub pose: Pose,
    /// Where on stage the character stands or enters from.
    pub from: StagePosition,
    pub mood: Mood,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShotCamera {
    #[serde(rename = "move")]
    pub movement: CameraMove,
    pub framing: Framing,
    /// The part of the picture that must stay in view the whole shot
    /// (faces). None: aim at the middle (a little higher on tall pictures).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<Focus>,
}

/// A box in the picture, in thousandths of its width and height (0 to
/// 1000), left < right and top < bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Focus {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

impl Focus {
    /// The box to keep for these faces (each `[left, top, right, bottom]`,
    /// 0 to 1 of the picture): all of them, with room for hair above and
    /// a little of the neck below, as a cameraman would frame them. None
    /// when there are no usable faces.
    pub fn around_faces(faces: &[[f32; 4]]) -> Option<Self> {
        let mut out: Option<[f32; 4]> = None;
        for f in faces {
            let [l, t, r, b] = *f;
            if !(l.is_finite() && t.is_finite() && r.is_finite() && b.is_finite())
                || r <= l
                || b <= t
            {
                continue;
            }
            let (w, h) = (r - l, b - t);
            let face = [l - 0.2 * w, t - 0.5 * h, r + 0.2 * w, b + 0.3 * h];
            out = Some(match out {
                None => face,
                Some(o) => [
                    o[0].min(face[0]),
                    o[1].min(face[1]),
                    o[2].max(face[2]),
                    o[3].max(face[3]),
                ],
            });
        }
        let [l, t, r, b] = out?;
        let k = |v: f32| (v.clamp(0.0, 1.0) * 1000.0).round() as u16;
        let focus = Self {
            left: k(l),
            top: k(t),
            right: k(r),
            bottom: k(b),
        };
        (focus.right > focus.left && focus.bottom > focus.top).then_some(focus)
    }

    /// `[left, top, right, bottom]`, 0 to 1.
    pub fn unit(&self) -> [f32; 4] {
        [
            f32::from(self.left) / 1000.0,
            f32::from(self.top) / 1000.0,
            f32::from(self.right) / 1000.0,
            f32::from(self.bottom) / 1000.0,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    /// `narrator`, or a character id from the story bible.
    pub speaker: String,
    pub lang: Language,
    pub text: String,
}

/// Declares a closed list of words with their JSON spelling.
macro_rules! word_list {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            /// The word as written in the shot script.
            pub fn word(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }
    };
}

word_list!(
    /// Light of the day.
    TimeOfDay {
        Dawn = "dawn", Morning = "morning", Noon = "noon",
        Afternoon = "afternoon", Evening = "evening", Night = "night",
    }
);

word_list!(
    Weather {
        Clear = "clear", Cloudy = "cloudy", Rain = "rain",
        Storm = "storm", Fog = "fog", Wind = "wind",
    }
);

word_list!(
    Pose {
        Stand = "stand", Walk = "walk", Run = "run", Sit = "sit",
        Talk = "talk", Point = "point", Look = "look", Wave = "wave",
        Kneel = "kneel", Sleep = "sleep",
    }
);

word_list!(
    StagePosition { Left = "left", Center = "center", Right = "right" }
);

word_list!(
    Mood {
        Calm = "calm", Happy = "happy", Sad = "sad", Worried = "worried",
        Angry = "angry", Afraid = "afraid", Surprised = "surprised",
        Thoughtful = "thoughtful",
    }
);

word_list!(
    CameraMove {
        Still = "still", SlowPush = "slow_push", SlowPull = "slow_pull",
        PanLeft = "pan_left", PanRight = "pan_right",
        TiltUp = "tilt_up", TiltDown = "tilt_down", Drift = "drift",
    }
);

word_list!(
    Framing { Wide = "wide", Medium = "medium", Close = "close" }
);

/// Why a shot script was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ShotScriptError {
    /// Not JSON at all, or broken JSON.
    #[error("not valid JSON (line {line}, column {column}): {message}")]
    NotJson {
        line: usize,
        column: usize,
        message: String,
    },
    #[error("missing \"version\" number")]
    MissingVersion,
    #[error("shot script version {0} is not supported (this app reads version 1)")]
    UnsupportedVersion(u64),
    /// JSON, but a field is unknown, missing or has a word not on the list.
    #[error("at {path}: {message}")]
    Shape { path: String, message: String },
    /// Well formed, but breaks a rule (unknown set, numbering …).
    #[error("{} problem(s):\n{}", .0.len(), crate::issue::issues_to_text(.0))]
    Invalid(Vec<Issue>),
}

impl ShotScriptError {
    /// The issues as a list, for fix-up prompts.
    pub fn issues(&self) -> Vec<Issue> {
        match self {
            ShotScriptError::Invalid(issues) => issues.clone(),
            ShotScriptError::Shape { path, message } => {
                vec![Issue {
                    shot: shot_from_path(path),
                    field: path.clone(),
                    message: message.clone(),
                }]
            }
            other => vec![Issue::new("script", other.to_string())],
        }
    }
}

/// Finds the shot number from a path like `shots[2].camera.move` (index 2
/// is shot 3). Only a guess for messages; validation uses real numbers.
fn shot_from_path(path: &str) -> Option<u32> {
    let rest = path.strip_prefix("shots[")?;
    let end = rest.find(']')?;
    rest[..end].parse::<u32>().ok().map(|i| i + 1)
}

/// What a shot script is checked against.
#[derive(Clone, Copy, Debug)]
pub struct ScriptContext<'a> {
    pub bible: &'a StoryBible,
    /// How many scenes the reader found.
    pub scene_count: u32,
    /// The film's narration language. Every line must use it.
    pub language: Language,
}

impl ShotScript {
    /// Reads and fully checks a shot script. This is the only way model
    /// output should become a `ShotScript`.
    pub fn parse(json: &str, ctx: &ScriptContext<'_>) -> Result<ShotScript, ShotScriptError> {
        let script = Self::parse_shape(json)?;
        script.validate(ctx).map_err(ShotScriptError::Invalid)?;
        Ok(script)
    }

    /// Reads the JSON and checks its shape and version only.
    pub fn parse_shape(json: &str) -> Result<ShotScript, ShotScriptError> {
        // Look at the version first, so an old or new file gets a clear
        // message instead of a confusing field error.
        let value: serde_json::Value =
            serde_json::from_str(json).map_err(|e| ShotScriptError::NotJson {
                line: e.line(),
                column: e.column(),
                message: e.to_string(),
            })?;
        let version = value
            .get("version")
            .and_then(serde_json::Value::as_u64)
            .ok_or(ShotScriptError::MissingVersion)?;
        if !SUPPORTED_VERSIONS.iter().any(|&v| u64::from(v) == version) {
            return Err(ShotScriptError::UnsupportedVersion(version));
        }
        serde_path_to_error::deserialize(value).map_err(|e| ShotScriptError::Shape {
            path: e.path().to_string(),
            message: e.into_inner().to_string(),
        })
    }

    /// Checks the rules that JSON shape alone cannot. Returns every
    /// problem, not just the first.
    pub fn validate(&self, ctx: &ScriptContext<'_>) -> Result<(), Vec<Issue>> {
        let mut issues = Vec::new();
        if self.version != SHOT_SCRIPT_VERSION {
            issues.push(Issue::new(
                "version",
                format!("must be {SHOT_SCRIPT_VERSION}"),
            ));
        }
        if self.shots.is_empty() || self.shots.len() > MAX_SHOTS {
            issues.push(Issue::new("shots", format!("needs 1 to {MAX_SHOTS} shots")));
        }
        let mut last_scene = 0;
        for (i, shot) in self.shots.iter().enumerate() {
            let n = shot.shot;
            let want = i as u32 + 1;
            if n != want {
                issues.push(Issue::in_shot(
                    n,
                    "shot",
                    format!("shots must be numbered 1, 2, 3 …; expected {want}"),
                ));
            }
            if shot.scene == 0 || shot.scene > ctx.scene_count {
                issues.push(Issue::in_shot(
                    n,
                    "scene",
                    format!("scene must be 1 to {}", ctx.scene_count),
                ));
            } else if shot.scene < last_scene {
                issues.push(Issue::in_shot(n, "scene", "scenes must not go backwards"));
            }
            last_scene = last_scene.max(shot.scene);
            if ctx.bible.set(&shot.set).is_none() {
                issues.push(Issue::in_shot(
                    n,
                    "set",
                    format!("unknown set \"{}\"; use one from the story bible", shot.set),
                ));
            }
            if shot.cast.len() > MAX_CAST_PER_SHOT {
                issues.push(Issue::in_shot(
                    n,
                    "cast",
                    format!("at most {MAX_CAST_PER_SHOT} characters per shot"),
                ));
            }
            let mut seen = BTreeSet::new();
            for c in &shot.cast {
                if ctx.bible.character(&c.id).is_none() {
                    issues.push(Issue::in_shot(
                        n,
                        "cast",
                        format!("unknown character \"{}\"", c.id),
                    ));
                }
                if !seen.insert(c.id.as_str()) {
                    issues.push(Issue::in_shot(
                        n,
                        "cast",
                        format!("\"{}\" appears twice", c.id),
                    ));
                }
            }
            if let Some(ms) = shot.duration_ms {
                let secs = f64::from(ms) / 1000.0;
                if !(MIN_SHOT_SECONDS..=MAX_SHOT_SECONDS).contains(&secs) {
                    issues.push(Issue::in_shot(
                        n,
                        "seconds",
                        format!("must be {MIN_SHOT_SECONDS} to {MAX_SHOT_SECONDS} (now {secs})"),
                    ));
                }
            }
            if let Some(line) = &shot.line {
                if line.speaker != NARRATOR && ctx.bible.character(&line.speaker).is_none() {
                    issues.push(Issue::in_shot(
                        n,
                        "line.speaker",
                        format!("unknown speaker \"{}\"", line.speaker),
                    ));
                }
                if line.lang != ctx.language {
                    issues.push(Issue::in_shot(
                        n,
                        "line.lang",
                        format!("must be \"{}\"", ctx.language.code()),
                    ));
                }
                let len = line.text.chars().count();
                if line.text.trim().is_empty() || len > MAX_LINE_CHARS {
                    issues.push(Issue::in_shot(
                        n,
                        "line.text",
                        format!("must be 1 to {MAX_LINE_CHARS} characters (now {len})"),
                    ));
                }
            }
        }
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues)
        }
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("shot script always serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_keeps_every_face_with_room_for_hair() {
        // One face in the top part of a tall photo.
        let f = Focus::around_faces(&[[0.4, 0.2, 0.6, 0.35]]).unwrap();
        assert_eq!(
            (f.left, f.top, f.right, f.bottom),
            (360, 125, 640, 395),
            "hair above, neck below, a little at the sides"
        );
        // Two faces: one box around both. Edges stay inside the picture.
        let f = Focus::around_faces(&[[0.0, 0.02, 0.1, 0.12], [0.8, 0.5, 0.95, 0.65]]).unwrap();
        assert_eq!((f.left, f.top, f.right, f.bottom), (0, 0, 980, 695));
        // Nothing usable: no focus.
        assert_eq!(Focus::around_faces(&[]), None);
        assert_eq!(
            Focus::around_faces(&[[0.5, 0.5, 0.4, 0.6], [f32::NAN, 0.0, 1.0, 1.0]]),
            None
        );
        // Old scripts without "focus" still read; it is not written when None.
        let cam: ShotCamera =
            serde_json::from_str(r#"{"move": "still", "framing": "wide"}"#).unwrap();
        assert_eq!(cam.focus, None);
        assert!(!serde_json::to_string(&cam).unwrap().contains("focus"));
    }
    use crate::{Character, SetDef};

    fn bible() -> StoryBible {
        StoryBible {
            characters: vec![
                Character {
                    id: "ammu".into(),
                    name: "Ammu".into(),
                    look: "girl".into(),
                },
                Character {
                    id: "appu".into(),
                    name: "Appu".into(),
                    look: "boy".into(),
                },
            ],
            sets: vec![SetDef {
                id: "village_road".into(),
                name: "Village road".into(),
                look: "mud road".into(),
            }],
        }
    }

    fn ctx(b: &StoryBible) -> ScriptContext<'_> {
        ScriptContext {
            bible: b,
            scene_count: 2,
            language: Language::Malayalam,
        }
    }

    const GOOD: &str = r#"{"version": 1, "shots": [
      {"shot": 1, "scene": 1, "set": "village_road", "time": "evening", "weather": "rain",
       "cast": [{"id": "ammu", "pose": "walk", "from": "left", "mood": "worried"}],
       "camera": {"move": "slow_push", "framing": "wide"}, "seconds": 4.5,
       "line": {"speaker": "narrator", "lang": "ml", "text": "മഴ പെയ്യുന്നുണ്ടായിരുന്നു."}},
      {"shot": 2, "scene": 2, "set": "village_road", "time": "night", "weather": "clear",
       "camera": {"move": "still", "framing": "close"}}
    ]}"#;

    /// Replaces one piece of the good script.
    fn with(from: &str, to: &str) -> String {
        assert!(GOOD.contains(from), "test bug: {from} not in GOOD");
        GOOD.replacen(from, to, 1)
    }

    #[test]
    fn good_script_parses() {
        let b = bible();
        let s = ShotScript::parse(GOOD, &ctx(&b)).unwrap();
        assert_eq!(s.shots.len(), 2);
        assert_eq!(s.shots[0].camera.movement, CameraMove::SlowPush);
        assert_eq!(s.shots[0].cast[0].from, StagePosition::Left);
        assert!(s.shots[1].cast.is_empty());
        assert!(s.shots[1].line.is_none());
        // Shot length: 4.5 s from the script, the default without one.
        assert_eq!(s.shots[0].duration_ms, Some(4500));
        assert_eq!(s.shots[0].script_ms(), 4500);
        assert_eq!(s.shots[1].script_ms(), DEFAULT_SHOT_MS);
        assert!(s.to_json_pretty().contains("\"seconds\": 4.5"));
    }

    #[test]
    fn shot_length_must_be_sensible() {
        let b = bible();
        let e =
            ShotScript::parse(&with("\"seconds\": 4.5", "\"seconds\": 30"), &ctx(&b)).unwrap_err();
        assert!(e.to_string().contains("seconds: must be 1.5 to 12"), "{e}");
        let e =
            ShotScript::parse(&with("\"seconds\": 4.5", "\"seconds\": -2"), &ctx(&b)).unwrap_err();
        assert!(e.to_string().contains("seconds must be a number"), "{e}");
        let e = ShotScript::parse(&with("\"seconds\": 4.5", "\"seconds\": \"long\""), &ctx(&b))
            .unwrap_err();
        assert!(e.to_string().contains("shots[0].seconds"), "{e}");
    }

    #[test]
    fn round_trips_through_json() {
        let b = bible();
        let s = ShotScript::parse(GOOD, &ctx(&b)).unwrap();
        let again = ShotScript::parse(&s.to_json_pretty(), &ctx(&b)).unwrap();
        assert_eq!(s, again);
        // The JSON field is "move", not the Rust name.
        assert!(s.to_json_pretty().contains("\"move\": \"slow_push\""));
    }

    #[test]
    fn broken_json_says_where() {
        let err = ShotScript::parse_shape("{\"version\": 1,").unwrap_err();
        assert!(
            matches!(err, ShotScriptError::NotJson { line: 1, .. }),
            "{err}"
        );
    }

    #[test]
    fn version_is_required_and_checked() {
        assert_eq!(
            ShotScript::parse_shape(r#"{"shots": []}"#),
            Err(ShotScriptError::MissingVersion)
        );
        assert_eq!(
            ShotScript::parse_shape(&with("\"version\": 1", "\"version\": 2")),
            Err(ShotScriptError::UnsupportedVersion(2))
        );
        assert_eq!(
            ShotScript::parse_shape(&with("\"version\": 1", "\"version\": \"1\"")),
            Err(ShotScriptError::MissingVersion)
        );
    }

    #[test]
    fn unknown_camera_move_points_at_the_field() {
        let err = ShotScript::parse_shape(&with("slow_push", "crash_zoom")).unwrap_err();
        match &err {
            ShotScriptError::Shape { path, message } => {
                assert_eq!(path, "shots[0].camera.move");
                assert!(message.contains("crash_zoom"), "{message}");
                assert!(
                    message.contains("slow_push"),
                    "lists allowed words: {message}"
                );
            }
            other => panic!("wrong error {other:?}"),
        }
        assert_eq!(err.issues()[0].shot, Some(1));
    }

    #[test]
    fn unknown_field_is_refused() {
        let err = ShotScript::parse_shape(&with(
            "\"framing\": \"wide\"",
            "\"framing\": \"wide\", \"lens\": 35",
        ))
        .unwrap_err();
        assert!(
            matches!(&err, ShotScriptError::Shape { path, .. } if path == "shots[0].camera.lens"),
            "{err}"
        );
        let err = ShotScript::parse_shape(&with(
            "{\"version\": 1,",
            "{\"version\": 1, \"music\": \"sad\",",
        ))
        .unwrap_err();
        assert!(matches!(err, ShotScriptError::Shape { .. }), "{err}");
    }

    #[test]
    fn missing_field_is_refused() {
        let err = ShotScript::parse_shape(&with("\"weather\": \"rain\",", "")).unwrap_err();
        match err {
            ShotScriptError::Shape { message, .. } => assert!(message.contains("weather")),
            other => panic!("wrong error {other:?}"),
        }
    }

    #[test]
    fn every_closed_list_rejects_strangers() {
        for (from, to) in [
            ("\"evening\"", "\"midnight\""),
            ("\"rain\"", "\"snow\""),
            ("\"walk\"", "\"dance\""),
            ("\"left\"", "\"offstage\""),
            ("\"worried\"", "\"bored\""),
            ("\"wide\"", "\"ultra\""),
            ("\"lang\": \"ml\"", "\"lang\": \"ta\""),
        ] {
            let err = ShotScript::parse_shape(&with(from, to));
            assert!(
                matches!(err, Err(ShotScriptError::Shape { .. })),
                "{from} -> {to}: {err:?}"
            );
        }
    }

    #[test]
    fn rules_are_checked_against_the_bible() {
        let b = bible();
        let bad = with("\"set\": \"village_road\"", "\"set\": \"moon_base\"")
            .replacen("\"id\": \"ammu\"", "\"id\": \"raju\"", 1)
            .replacen("\"speaker\": \"narrator\"", "\"speaker\": \"appu_x\"", 1)
            .replacen("\"lang\": \"ml\"", "\"lang\": \"hi\"", 1)
            .replacen("\"scene\": 2", "\"scene\": 9", 1);
        let err = ShotScript::parse(&bad, &ctx(&b)).unwrap_err();
        let issues = err.issues();
        let fields: Vec<_> = issues.iter().map(|i| (i.shot, i.field.as_str())).collect();
        assert_eq!(
            fields,
            vec![
                (Some(1), "set"),
                (Some(1), "cast"),
                (Some(1), "line.speaker"),
                (Some(1), "line.lang"),
                (Some(2), "scene"),
            ]
        );
        assert!(err.to_string().contains("moon_base"));
    }

    #[test]
    fn numbering_scene_order_and_limits() {
        let b = bible();
        let bad = with("\"shot\": 2", "\"shot\": 5");
        let issues = ShotScript::parse(&bad, &ctx(&b)).unwrap_err().issues();
        assert_eq!(issues[0].field, "shot");

        // Scenes may not go backwards.
        let bad = with("\"scene\": 1", "\"scene\": 2").replacen(
            "\"scene\": 2, \"set\": \"village_road\", \"time\": \"night\"",
            "\"scene\": 1, \"set\": \"village_road\", \"time\": \"night\"",
            1,
        );
        let issues = ShotScript::parse(&bad, &ctx(&b)).unwrap_err().issues();
        assert!(
            issues.iter().any(|i| i.message.contains("backwards")),
            "{issues:?}"
        );

        // Long line.
        let long = "അ".repeat(MAX_LINE_CHARS + 1);
        let bad = with("മഴ പെയ്യുന്നുണ്ടായിരുന്നു.", &long);
        let issues = ShotScript::parse(&bad, &ctx(&b)).unwrap_err().issues();
        assert_eq!(issues[0].field, "line.text");

        // Same character twice.
        let bad = with(
            "\"cast\": [{\"id\": \"ammu\", \"pose\": \"walk\", \"from\": \"left\", \"mood\": \"worried\"}]",
            "\"cast\": [{\"id\": \"ammu\", \"pose\": \"walk\", \"from\": \"left\", \"mood\": \"worried\"}, {\"id\": \"ammu\", \"pose\": \"sit\", \"from\": \"right\", \"mood\": \"calm\"}]",
        );
        let issues = ShotScript::parse(&bad, &ctx(&b)).unwrap_err().issues();
        assert!(issues[0].message.contains("twice"));

        // Empty film.
        let issues = ShotScript::parse(r#"{"version":1,"shots":[]}"#, &ctx(&b))
            .unwrap_err()
            .issues();
        assert_eq!(issues[0].field, "shots");
    }

    #[test]
    fn word_lists_match_their_json() {
        for m in CameraMove::ALL {
            let json = serde_json::to_string(m).unwrap();
            assert_eq!(json, format!("\"{}\"", m.word()));
        }
        assert_eq!(Pose::ALL.len(), 10);
    }
}
