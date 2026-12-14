//! A fake language model. It reads the JSON input of each prompt and
//! answers like a careful model would, without any AI.

use serde_json::{Value, json};
use storyfilm_application::prompts;
use storyfilm_application::{LanguageModel, Model, PortError, Role};
use storyfilm_domain::shotscript::{MAX_LINE_CHARS, MAX_SHOTS};
use storyfilm_domain::{CameraMove, Framing, Mood, Pose, StagePosition, TimeOfDay, Weather};

use crate::FakeWorld;
use crate::samples::{paragraphs, sentences};

const NAME: &str = "language";

pub struct FakeLanguageModel {
    world: FakeWorld,
    loaded: bool,
    bad_director_answers: u32,
}

impl FakeLanguageModel {
    pub fn new(world: &FakeWorld, bad_director_answers: u32) -> Self {
        Self {
            world: world.clone(),
            loaded: false,
            bad_director_answers,
        }
    }
}

impl Model for FakeLanguageModel {
    fn name(&self) -> String {
        "fake language model 1".into()
    }

    fn load(&mut self) -> Result<(), PortError> {
        self.loaded = true;
        self.world.loaded(NAME);
        Ok(())
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.world.unloaded(NAME);
    }
}

impl LanguageModel for FakeLanguageModel {
    fn generate(&mut self, role: Role, prompt: &str) -> Result<String, PortError> {
        if !self.loaded {
            return Err(PortError::new("language model used before loading"));
        }
        self.world.call(format!("language.generate {}", role.id()));
        let input =
            prompts::input_of(prompt).ok_or_else(|| PortError::new("prompt has no JSON input"))?;
        let answer = match role {
            Role::Reader => read_scenes(&input),
            Role::StoryKeeper => story_bible(),
            Role::Director => {
                let fixing = input.get("fix").is_some();
                let mut script = direct(&input);
                if self.bad_director_answers > 0 && !fixing {
                    self.bad_director_answers -= 1;
                    script["shots"][0]["camera"]["move"] = json!("crash_zoom");
                } else if self.bad_director_answers > 0 {
                    // Still wrong even when asked to fix it.
                    self.bad_director_answers -= 1;
                    script["shots"][0]["set"] = json!("moon_base");
                }
                script
            }
        };
        // Real models often wrap JSON in a fence; the runner must cope.
        Ok(format!("```json\n{answer}\n```"))
    }
}

fn read_scenes(input: &Value) -> Value {
    let text = input["text"].as_str().unwrap_or_default();
    let mut paras = paragraphs(text);
    // At most 3 scenes: merge the rest into the last one.
    if paras.len() > 3 {
        let rest = paras.split_off(2).join("\n\n");
        paras.push(rest);
    }
    let scenes: Vec<Value> = paras
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let first = sentences(p).into_iter().next().unwrap_or_default();
            json!({
                "number": i + 1,
                "title": format!("Scene {}", i + 1),
                "summary": first.chars().take(80).collect::<String>(),
                "text": p,
            })
        })
        .collect();
    json!({ "scenes": scenes })
}

fn story_bible() -> Value {
    json!({
        "characters": [
            {"id": "ammu", "name": "Ammu",
             "look": "girl of ten, two black plaits, green skirt, red ribbon"},
            {"id": "appu", "name": "Appu",
             "look": "boy of twelve, short hair, blue shirt, khaki shorts"}
        ],
        "sets": [
            {"id": "village_road", "name": "Village road",
             "look": "red mud road between coconut palms"},
            {"id": "river_bank", "name": "River bank",
             "look": "wide brown river, small boats, tall grass"},
            {"id": "home", "name": "Home",
             "look": "small house with a tiled roof and a veranda with an oil lamp"}
        ]
    })
}

fn pick<T: Copy>(list: &[T], i: usize) -> T {
    list[i % list.len()]
}

fn direct(input: &Value) -> Value {
    let lang = input["language"].as_str().unwrap_or("en");
    let set_ids: Vec<String> = input["bible"]["sets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let cast_ids: Vec<String> = input["bible"]["characters"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| c["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let times = [
        TimeOfDay::Evening,
        TimeOfDay::Afternoon,
        TimeOfDay::Night,
        TimeOfDay::Morning,
    ];
    let weathers = [
        Weather::Clear,
        Weather::Wind,
        Weather::Rain,
        Weather::Cloudy,
    ];
    let mut shots = Vec::new();
    let empty = Vec::new();
    let scenes = input["scenes"].as_array().unwrap_or(&empty);
    'scenes: for (si, scene) in scenes.iter().enumerate() {
        let number = scene["number"].as_u64().unwrap_or(si as u64 + 1);
        for sentence in sentences(scene["text"].as_str().unwrap_or_default()) {
            if shots.len() == MAX_SHOTS {
                break 'scenes;
            }
            let k = shots.len();
            let mut cast = Vec::new();
            for (ci, id) in cast_ids.iter().enumerate().take(1 + k % 2) {
                cast.push(json!({
                    "id": id,
                    "pose": pick(Pose::ALL, k + ci).word(),
                    "from": pick(StagePosition::ALL, k + ci * 2).word(),
                    "mood": pick(Mood::ALL, k + ci).word(),
                }));
            }
            let text: String = sentence.chars().take(MAX_LINE_CHARS).collect();
            shots.push(json!({
                "shot": k + 1,
                "scene": number,
                "set": set_ids.get(si % set_ids.len().max(1)).cloned().unwrap_or_default(),
                "time": pick(&times, si).word(),
                "weather": pick(&weathers, si + k / 3).word(),
                "cast": cast,
                "camera": {
                    "move": pick(CameraMove::ALL, k).word(),
                    "framing": pick(Framing::ALL, k).word(),
                },
                "seconds": 3 + k % 3,
                "line": {"speaker": "narrator", "lang": lang, "text": text},
            }));
        }
    }
    json!({"version": 1, "shots": shots})
}
