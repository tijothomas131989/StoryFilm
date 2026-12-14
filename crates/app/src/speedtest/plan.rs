//! Which files the chosen models need, which are already on the phone, and
//! whether the rest fits. Shown before anything downloads.

use std::path::{Path, PathBuf};

use storyfilm_domain::models::{self, ModelFile};

/// Keep this much free after downloading, so the phone stays healthy.
pub const SPARE_BYTES: u64 = 1_500_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilePlan {
    pub file: &'static ModelFile,
    pub path: PathBuf,
    /// Bytes already on the phone (a finished file, or part of one).
    pub have: u64,
}

impl FilePlan {
    pub fn is_ready(&self) -> bool {
        self.have == self.file.bytes
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub candidates: Vec<&'static str>,
    pub files: Vec<FilePlan>,
    pub free_bytes: u64,
}

impl Plan {
    /// `free_bytes` is the phone's free storage now.
    pub fn new(models_dir: &Path, candidates: &[&'static str], free_bytes: u64) -> Self {
        let files = models::files_for(candidates)
            .into_iter()
            .map(|file| {
                let path = models_dir.join(file.local_name());
                let done = path.metadata().map(|m| m.len()).unwrap_or(0);
                let have = if done == file.bytes {
                    done
                } else {
                    // A half-done download is kept and resumed.
                    let part = PathBuf::from(format!("{}.part", path.display()));
                    part.metadata()
                        .map(|m| m.len().min(file.bytes))
                        .unwrap_or(0)
                };
                FilePlan { file, path, have }
            })
            .collect();
        Self {
            candidates: candidates.to_vec(),
            files,
            free_bytes,
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.file.bytes).sum()
    }

    /// Bytes still to download.
    pub fn to_download(&self) -> u64 {
        self.files.iter().map(|f| f.file.bytes - f.have).sum()
    }

    /// Fits with room to spare? (0 free means unknown: allowed.)
    pub fn fits(&self) -> bool {
        self.free_bytes == 0 || self.to_download() + SPARE_BYTES <= self.free_bytes
    }

    /// One line for the screen.
    pub fn summary(&self) -> String {
        if self.candidates.is_empty() {
            return "Tick at least one model.".into();
        }
        let need = self.to_download();
        let mut s = if need == 0 {
            format!(
                "All {} files are on the phone ({}).",
                self.files.len(),
                gb(self.total_bytes())
            )
        } else {
            format!(
                "To download: {} of {} in {} files.",
                gb(need),
                gb(self.total_bytes()),
                self.files.iter().filter(|f| !f.is_ready()).count()
            )
        };
        if self.free_bytes > 0 {
            s.push_str(&format!(" Free on phone: {}.", gb(self.free_bytes)));
            if !self.fits() {
                s.push_str(&format!(
                    " Not enough space: free up {} or untick a model.",
                    gb(need + SPARE_BYTES - self.free_bytes)
                ));
            }
        }
        s
    }

    /// Size and state of one candidate's files, e.g. "2.6 GB, on phone".
    pub fn candidate_line(&self, candidate: &str, models_dir: &Path) -> String {
        let Some(c) = models::candidate(candidate) else {
            return String::new();
        };
        let files: Vec<&'static ModelFile> =
            c.file_ids().into_iter().filter_map(models::file).collect();
        let bytes: u64 = files.iter().map(|f| f.bytes).sum();
        let ready = files.iter().all(|f| {
            models_dir
                .join(f.local_name())
                .metadata()
                .is_ok_and(|m| m.len() == f.bytes)
        });
        format!("{}{}", gb(bytes), if ready { ", on phone" } else { "" })
    }
}

/// "3.35 GB" (1 GB = 1,000,000,000 bytes, as phones show storage).
pub fn gb(bytes: u64) -> String {
    let g = bytes as f64 / 1e9;
    if g >= 10.0 {
        format!("{g:.1} GB")
    } else if g >= 0.995 {
        format!("{g:.2} GB")
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_shared_files_once_and_checks_space() {
        let dir = std::env::temp_dir().join(format!("sf-plan-{}", std::process::id()));
        let p = Plan::new(&dir, &["qwen3_4b", "flux2_klein_4b"], 100_000_000_000);
        // Qwen3 is both a director and the klein text reader: one download.
        assert_eq!(
            p.files
                .iter()
                .filter(|f| f.file.id == "qwen3_4b_q4km")
                .count(),
            1
        );
        assert_eq!(p.to_download(), p.total_bytes());
        assert!(p.fits());
        assert!(p.summary().starts_with("To download: "), "{}", p.summary());

        let small = Plan::new(&dir, &["gemma4_e2b"], 2_000_000_000);
        assert!(!small.fits());
        assert!(small.summary().contains("Not enough space"));
        assert_eq!(
            Plan::new(&dir, &[], 0).summary(),
            "Tick at least one model."
        );
    }

    #[test]
    fn sizes_read_like_a_phone() {
        assert_eq!(gb(3_349_516_256), "3.35 GB");
        assert_eq!(gb(10_400_000_000), "10.4 GB");
        assert_eq!(gb(168_120_878), "168 MB");
    }
}
