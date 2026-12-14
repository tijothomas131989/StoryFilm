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

/// Reads JSON into `T` strictly. On failure the issue names the exact
/// path, like `scenes[1].title`.
pub fn parse_json<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, Issue> {
    let mut de = serde_json::Deserializer::from_str(json);
    let value = serde_path_to_error::deserialize(&mut de).map_err(|e| {
        let path = e.path().to_string();
        Issue::new(
            if path == "." {
                "json".to_string()
            } else {
                path
            },
            e.into_inner().to_string(),
        )
    })?;
    de.end()
        .map_err(|e| Issue::new("json", format!("extra text after the JSON: {e}")))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SceneList;

    #[test]
    fn parse_json_names_the_path() {
        let err = parse_json::<SceneList>(r#"{"scenes":[{"number":1,"title":"a","summary":"b"}]}"#)
            .unwrap_err();
        assert_eq!(err.field, "scenes[0]");
        assert!(err.message.contains("text"), "{err}");
        let err = parse_json::<SceneList>(r#"{"scenes":[]} more"#).unwrap_err();
        assert!(err.message.contains("extra text"), "{err}");
        assert!(parse_json::<SceneList>(r#"{"scenes":[]}"#).is_ok());
    }
}
