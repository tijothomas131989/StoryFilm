use serde::{Deserialize, Serialize};

/// Languages version 1 supports. More are added one tested pack at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Language {
    #[serde(rename = "ml")]
    Malayalam,
    #[serde(rename = "hi")]
    Hindi,
    #[serde(rename = "en")]
    English,
}

impl Language {
    pub const ALL: [Language; 3] = [Language::Malayalam, Language::Hindi, Language::English];

    /// ISO 639-1 code, as used in the shot script.
    pub fn code(self) -> &'static str {
        match self {
            Language::Malayalam => "ml",
            Language::Hindi => "hi",
            Language::English => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Language> {
        Language::ALL.into_iter().find(|l| l.code() == code)
    }

    /// The language's name in English.
    pub fn name(self) -> &'static str {
        match self {
            Language::Malayalam => "Malayalam",
            Language::Hindi => "Hindi",
            Language::English => "English",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Language;

    #[test]
    fn codes_round_trip() {
        for l in Language::ALL {
            assert_eq!(Language::from_code(l.code()), Some(l));
            let json = serde_json::to_string(&l).unwrap();
            assert_eq!(json, format!("\"{}\"", l.code()));
        }
        assert_eq!(Language::from_code("ta"), None);
    }
}
