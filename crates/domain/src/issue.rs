use std::fmt;

/// One problem found while checking model output or user input.
///
/// `shot` is set when the problem belongs to one shot, so the director can
/// be asked to fix just that shot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    pub shot: Option<u32>,
    /// Where the problem is, like `camera.move` or `shots`.
    pub field: String,
    pub message: String,
}

impl Issue {
    pub fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            shot: None,
            field: field.into(),
            message: message.into(),
        }
    }

    pub fn in_shot(shot: u32, field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            shot: Some(shot),
            field: field.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.shot {
            Some(n) => write!(f, "shot {n}, {}: {}", self.field, self.message),
            None => write!(f, "{}: {}", self.field, self.message),
        }
    }
}

/// Joins issues into one line each, for logs and for fix-up prompts.
pub fn issues_to_text(issues: &[Issue]) -> String {
    issues
        .iter()
        .map(|i| format!("- {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}
