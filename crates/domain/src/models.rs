//! The AI models StoryFilm can download: exact files (pinned revision, size
//! and SHA-256), their licences, and how to run them.
//!
//! The app downloads only from Hugging Face. `huggingface.co` answers with a
//! redirect to its download servers under `hf.co`. Nothing else is allowed.

/// The download URL host, and the domain its download servers live under.
pub const DOWNLOAD_HOST: &str = "huggingface.co";
/// Downloads may come from these domains and their subdomains: Hugging Face
/// itself and its download servers (for example `us.aws.cdn.hf.co`).
/// The Kotlin downloader has the same list (checked by CI).
pub const DOWNLOAD_DOMAINS: [&str; 2] = ["huggingface.co", "hf.co"];

/// True only for Hugging Face hosts (see [`DOWNLOAD_DOMAINS`]). Downloads
/// check every redirect against this.
pub fn is_allowed_download_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    DOWNLOAD_DOMAINS.iter().any(|domain| {
        if host == *domain {
            return true;
        }
        match host.strip_suffix(domain) {
            Some(prefix) if prefix.len() > 1 && prefix.ends_with('.') => prefix
                [..prefix.len() - 1]
                .split('.')
                .all(|label| {
                    !label.is_empty()
                        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                }),
            _ => false,
        }
    })
}

/// One file to download.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelFile {
    /// Our name for it; also its file name on the phone.
    pub id: &'static str,
    pub repo: &'static str,
    /// The exact commit, so the file can never change under us.
    pub revision: &'static str,
    pub path: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    /// SPDX id or licence name, as published with the file.
    pub licence: &'static str,
}

impl ModelFile {
    pub fn url(&self) -> String {
        format!(
            "https://{DOWNLOAD_HOST}/{}/resolve/{}/{}",
            self.repo, self.revision, self.path
        )
    }

    /// The name of the file on the phone: our id plus the original extension.
    pub fn local_name(&self) -> String {
        match self.path.rsplit_once('.') {
            Some((_, ext)) => format!("{}.{ext}", self.id),
            None => self.id.to_string(),
        }
    }
}

/// How a language model expects a chat message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatFormat {
    /// Gemma 4: `<|turn>user … <turn|>`. Thinking is off by default.
    Gemma4,
    /// Qwen3: ChatML, with an empty thinking block so it answers at once.
    Qwen3,
}

impl ChatFormat {
    /// Wraps one user message, ready for the model to answer.
    pub fn wrap(self, user: &str) -> String {
        match self {
            ChatFormat::Gemma4 => format!("<|turn>user\n{user}<turn|>\n<|turn>model\n"),
            ChatFormat::Qwen3 => format!(
                "<|im_start|>user\n{user}<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
            ),
        }
    }
}

/// Settings for one picture model. Paths are file ids from [`FILES`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureSetup {
    /// Main weights: `diffusion_model_path` (newer models) or `model_path`
    /// (Stable Diffusion 1.5 single files).
    pub diffusion: &'static str,
    pub single_file: bool,
    /// Text encoder (a language model), if the family uses one.
    pub llm: Option<&'static str>,
    pub vae: Option<&'static str>,
    pub lora: Option<&'static str>,
    pub steps: u32,
    pub cfg: f32,
    pub sampler: &'static str,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CandidateKind {
    Director {
        file: &'static str,
        format: ChatFormat,
    },
    Picture(PictureSetup),
}

/// A model to try in the speed test.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub id: &'static str,
    pub name: &'static str,
    pub kind: CandidateKind,
    /// Ticked when the speed test screen opens.
    pub default_on: bool,
    /// One line for the owner: what it is, why it is here.
    pub note: &'static str,
}

impl Candidate {
    pub fn is_director(&self) -> bool {
        matches!(self.kind, CandidateKind::Director { .. })
    }

    /// Every file this candidate needs, in download order.
    pub fn file_ids(&self) -> Vec<&'static str> {
        match self.kind {
            CandidateKind::Director { file, .. } => vec![file],
            CandidateKind::Picture(p) => [Some(p.diffusion), p.llm, p.vae, p.lora]
                .into_iter()
                .flatten()
                .collect(),
        }
    }
}

/// 16:9 is cropped from 768×448 (both sides must be multiples of 64 for
/// Stable Diffusion 1.5, and of 16 for the newer models).
pub const PICTURE_WIDTH: u32 = 768;
pub const PICTURE_HEIGHT: u32 = 448;

pub static FILES: &[ModelFile] = &[
    ModelFile {
        id: "gemma4_e2b_q4",
        repo: "google/gemma-4-E2B-it-qat-q4_0-gguf",
        revision: "675cff42a74c774d6cb76f76d8eacb49b48c9b93",
        path: "gemma-4-E2B_q4_0-it.gguf",
        bytes: 3_349_516_256,
        sha256: "fa401b55b07ee70a54c6dae3903c783a6e65064312529ea57175cb5f8dec6634",
        licence: "Apache-2.0",
    },
    ModelFile {
        id: "qwen3_4b_q4km",
        repo: "Qwen/Qwen3-4B-GGUF",
        revision: "bc640142c66e1fdd12af0bd68f40445458f3869b",
        path: "Qwen3-4B-Q4_K_M.gguf",
        bytes: 2_497_280_256,
        sha256: "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
        licence: "Apache-2.0",
    },
    ModelFile {
        id: "flux2_klein_4b_q4",
        repo: "leejet/FLUX.2-klein-4B-GGUF",
        revision: "3b1f5a9dc3abb32238b053aeb3d823c30afdacbd",
        path: "flux-2-klein-4b-Q4_0.gguf",
        bytes: 2_460_378_560,
        sha256: "d1023499ef3f2f82ff7c50e6778495195c1b6cc34835741778868428111f9ff4",
        licence: "Apache-2.0",
    },
    ModelFile {
        id: "flux2_vae",
        repo: "black-forest-labs/FLUX.2-klein-4B",
        revision: "e7b7dc27f91deacad38e78976d1f2b499d76a294",
        path: "vae/diffusion_pytorch_model.safetensors",
        bytes: 168_120_878,
        sha256: "ca70d2202afe6415bdbcb8793ba8cd99fd159cfe6192381504d6c4d3036e0f04",
        licence: "Apache-2.0",
    },
    ModelFile {
        id: "zimage_turbo_q3k",
        repo: "leejet/Z-Image-Turbo-GGUF",
        revision: "c61c0e422dc8b541b7548cf33a4ef8302b0f8085",
        path: "z_image_turbo-Q3_K.gguf",
        bytes: 3_143_559_104,
        sha256: "4b44bdaa7814f20d7cf144e3939bd93aa32f50660204dd0c2aea5c5376232980",
        licence: "Apache-2.0",
    },
    ModelFile {
        id: "flux1_ae",
        repo: "Comfy-Org/Z-Image-Turbo",
        revision: "6fc90a3b1b653e935a0d175e260736de25b84df5",
        path: "split_files/vae/ae.safetensors",
        bytes: 335_304_388,
        sha256: "afc8e28272cd15db3919bacdb6918ce9c1ed22e96cb12c4d5ed0fba823529e38",
        licence: "Apache-2.0",
    },
    ModelFile {
        id: "realistic_vision6_q8",
        repo: "second-state/Realistic_Vision_V6.0_B1-GGUF",
        revision: "81bf97de0845f1373bf99b7d9b541642deac3dab",
        path: "realisticVisionV60B1_v51HyperVAE-Q8_0.gguf",
        bytes: 1_765_950_304,
        sha256: "1325806de9a9a552c143fee1912a21aface359e01b7330ac72dce5aca9c193da",
        // The repackaged file is tagged Apache-2.0, but the original
        // Realistic Vision weights are CreativeML OpenRAIL-M.
        licence: "CreativeML-OpenRAIL-M",
    },
    ModelFile {
        id: "lcm_lora_sd15",
        repo: "latent-consistency/lcm-lora-sdv1-5",
        revision: "cf2fced511dbe7e26c8d1d397e728fbab875db4b",
        path: "pytorch_lora_weights.safetensors",
        bytes: 134_621_556,
        sha256: "8f90d840e075ff588a58e22c6586e2ae9a6f7922996ee6649a7f01072333afe4",
        licence: "OpenRAIL++",
    },
];

pub static CANDIDATES: &[Candidate] = &[
    Candidate {
        id: "gemma4_e2b",
        name: "Gemma 4 E2B (director)",
        kind: CandidateKind::Director {
            file: "gemma4_e2b_q4",
            format: ChatFormat::Gemma4,
        },
        default_on: true,
        note: "Google, 2026. Strong in Indian languages. Apache-2.0.",
    },
    Candidate {
        id: "qwen3_4b",
        name: "Qwen3 4B (director)",
        kind: CandidateKind::Director {
            file: "qwen3_4b_q4km",
            format: ChatFormat::Qwen3,
        },
        default_on: true,
        note: "Alibaba, 2025. Same file is the picture models' text reader. Apache-2.0.",
    },
    Candidate {
        id: "flux2_klein_4b",
        name: "FLUX.2 klein 4B (pictures)",
        kind: CandidateKind::Picture(PictureSetup {
            diffusion: "flux2_klein_4b_q4",
            single_file: false,
            llm: Some("qwen3_4b_q4km"),
            vae: Some("flux2_vae"),
            lora: None,
            steps: 4,
            cfg: 1.0,
            sampler: "euler",
            width: PICTURE_WIDTH,
            height: PICTURE_HEIGHT,
        }),
        default_on: true,
        note: "Black Forest Labs, 2026. Modern, 4 steps. Apache-2.0.",
    },
    Candidate {
        id: "realistic_vision_lcm",
        name: "Realistic Vision 6 + LCM (pictures)",
        kind: CandidateKind::Picture(PictureSetup {
            diffusion: "realistic_vision6_q8",
            single_file: true,
            llm: None,
            vae: None,
            lora: Some("lcm_lora_sd15"),
            steps: 6,
            cfg: 1.5,
            sampler: "lcm",
            width: PICTURE_WIDTH,
            height: PICTURE_HEIGHT,
        }),
        default_on: true,
        note: "Older and small, so fast. Photo look. CreativeML OpenRAIL-M (use rules apply).",
    },
    Candidate {
        id: "zimage_turbo",
        name: "Z-Image Turbo (pictures)",
        kind: CandidateKind::Picture(PictureSetup {
            diffusion: "zimage_turbo_q3k",
            single_file: false,
            llm: Some("qwen3_4b_q4km"),
            vae: Some("flux1_ae"),
            lora: None,
            steps: 8,
            cfg: 1.0,
            sampler: "euler",
            width: PICTURE_WIDTH,
            height: PICTURE_HEIGHT,
        }),
        default_on: false,
        note: "Alibaba, 2025. Very realistic but large (6B). Apache-2.0.",
    },
];

pub fn file(id: &str) -> Option<&'static ModelFile> {
    FILES.iter().find(|f| f.id == id)
}

pub fn candidate(id: &str) -> Option<&'static Candidate> {
    CANDIDATES.iter().find(|c| c.id == id)
}

/// The files the chosen candidates need, each once, in a stable order.
pub fn files_for(candidate_ids: &[&str]) -> Vec<&'static ModelFile> {
    let mut out: Vec<&'static ModelFile> = Vec::new();
    for id in candidate_ids {
        let Some(c) = candidate(id) else { continue };
        for fid in c.file_ids() {
            if let Some(f) = file(fid)
                && !out.iter().any(|o| o.id == f.id)
            {
                out.push(f);
            }
        }
    }
    out
}

/// Every problem in the catalogue. Tests keep this empty.
pub fn catalogue_problems() -> Vec<String> {
    let mut problems = Vec::new();
    for (i, f) in FILES.iter().enumerate() {
        if !crate::is_valid_id(f.id) {
            problems.push(format!("file id {:?} is not a valid id", f.id));
        }
        if FILES[..i].iter().any(|o| o.id == f.id) {
            problems.push(format!("file id {:?} appears twice", f.id));
        }
        if f.sha256.len() != 64 || !f.sha256.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
            problems.push(format!("{}: sha256 must be 64 lowercase hex digits", f.id));
        }
        if f.revision.len() != 40 || !f.revision.chars().all(|c| c.is_ascii_hexdigit()) {
            problems.push(format!("{}: revision must be a full commit id", f.id));
        }
        if f.bytes == 0 {
            problems.push(format!("{}: size is missing", f.id));
        }
        if f.path.contains("..") || f.repo.contains("..") {
            problems.push(format!("{}: path must not contain ..", f.id));
        }
        if !is_allowed_download_host(DOWNLOAD_HOST)
            || !f.url().starts_with("https://huggingface.co/")
        {
            problems.push(format!("{}: url is not on {DOWNLOAD_HOST}", f.id));
        }
    }
    for (i, c) in CANDIDATES.iter().enumerate() {
        if CANDIDATES[..i].iter().any(|o| o.id == c.id) {
            problems.push(format!("candidate {:?} appears twice", c.id));
        }
        for fid in c.file_ids() {
            if file(fid).is_none() {
                problems.push(format!("candidate {}: unknown file {fid}", c.id));
            }
        }
        if let CandidateKind::Picture(p) = c.kind {
            if p.width % 64 != 0 || p.height % 64 != 0 {
                problems.push(format!(
                    "candidate {}: picture size must be multiples of 64",
                    c.id
                ));
            }
            if p.steps == 0 || p.steps > 50 {
                problems.push(format!("candidate {}: steps out of range", c.id));
            }
        }
    }
    let directors = CANDIDATES
        .iter()
        .filter(|c| c.is_director() && c.default_on)
        .count();
    let pictures = CANDIDATES
        .iter()
        .filter(|c| !c.is_director() && c.default_on)
        .count();
    if directors < 1 || pictures < 2 {
        problems.push("the default test needs a director and at least two picture models".into());
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_is_valid() {
        assert_eq!(catalogue_problems(), Vec::<String>::new());
    }

    #[test]
    fn hosts() {
        assert!(is_allowed_download_host("huggingface.co"));
        assert!(is_allowed_download_host("cas-bridge.xethub.hf.co"));
        assert!(is_allowed_download_host("us.aws.cdn.hf.co"));
        assert!(is_allowed_download_host("CDN-LFS.HF.CO"));
        assert!(is_allowed_download_host("hf.co"));
        assert!(is_allowed_download_host("cdn-lfs.huggingface.co"));
        assert!(!is_allowed_download_host("evilhf.co"));
        assert!(!is_allowed_download_host("huggingface.co.evil.com"));
        assert!(!is_allowed_download_host("x.huggingface.com"));
        assert!(!is_allowed_download_host("a..hf.co"));
        assert!(!is_allowed_download_host("example.com"));
        assert!(!is_allowed_download_host(""));
    }

    #[test]
    fn urls_and_names() {
        let f = file("flux2_vae").unwrap();
        assert_eq!(
            f.url(),
            "https://huggingface.co/black-forest-labs/FLUX.2-klein-4B/resolve/e7b7dc27f91deacad38e78976d1f2b499d76a294/vae/diffusion_pytorch_model.safetensors"
        );
        assert_eq!(f.local_name(), "flux2_vae.safetensors");
    }

    #[test]
    fn shared_files_download_once() {
        let files = files_for(&["qwen3_4b", "flux2_klein_4b", "zimage_turbo"]);
        let ids: Vec<_> = files.iter().map(|f| f.id).collect();
        assert_eq!(
            ids,
            [
                "qwen3_4b_q4km",
                "flux2_klein_4b_q4",
                "flux2_vae",
                "zimage_turbo_q3k",
                "flux1_ae"
            ]
        );
    }

    #[test]
    fn chat_formats() {
        assert_eq!(
            ChatFormat::Gemma4.wrap("hi"),
            "<|turn>user\nhi<turn|>\n<|turn>model\n"
        );
        assert!(
            ChatFormat::Qwen3
                .wrap("hi")
                .ends_with("<think>\n\n</think>\n\n")
        );
    }
}
