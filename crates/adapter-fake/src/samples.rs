//! A short sample story in each version 1 language, written for StoryFilm
//! (no copyright issues). Paragraphs are scenes; sentences become shots.

use storyfilm_domain::Language;

pub const TITLE_EN: &str = "Ammu and the Paper Kite";

pub fn title(language: Language) -> &'static str {
    match language {
        Language::Malayalam => "അമ്മുവും കടലാസ് പട്ടവും",
        Language::Hindi => "अम्मू और कागज़ की पतंग",
        Language::English => TITLE_EN,
    }
}

pub fn chapter(language: Language) -> &'static str {
    match language {
        Language::English => {
            "In a small village by the river lived a girl named Ammu. \
             Every evening, she ran down the road with her red paper kite.\n\n\
             One day, the wind grew strong and the sky turned grey. \
             The kite string snapped, and the kite flew away over the river.\n\n\
             Her brother Appu waded in and caught it from the water. \
             That night, they dried the kite together by the lamp."
        }
        Language::Malayalam => {
            "പുഴയോരത്തെ ഒരു ചെറിയ ഗ്രാമത്തിൽ അമ്മു എന്നൊരു പെൺകുട്ടി താമസിച്ചിരുന്നു. \
             എല്ലാ വൈകുന്നേരവും അവൾ തന്റെ ചുവന്ന കടലാസ് പട്ടവുമായി വഴിയിലൂടെ ഓടി.\n\n\
             ഒരു ദിവസം കാറ്റ് ശക്തമായി, ആകാശം ഇരുണ്ടു. \
             പട്ടത്തിന്റെ ചരട് പൊട്ടി, പട്ടം പുഴയ്ക്കു മുകളിലൂടെ പറന്നുപോയി.\n\n\
             അവളുടെ സഹോദരൻ അപ്പു വെള്ളത്തിലിറങ്ങി അത് പിടിച്ചെടുത്തു. \
             അന്നു രാത്രി അവർ ഒരുമിച്ച് വിളക്കിനരികിൽ പട്ടം ഉണക്കി."
        }
        Language::Hindi => {
            "नदी किनारे एक छोटे से गाँव में अम्मू नाम की एक लड़की रहती थी। \
             हर शाम वह अपनी लाल कागज़ की पतंग लेकर सड़क पर दौड़ती थी।\n\n\
             एक दिन हवा तेज़ हो गई और आसमान धूसर हो गया। \
             पतंग की डोर टूट गई और पतंग नदी के ऊपर उड़ गई।\n\n\
             उसका भाई अप्पू पानी में उतरा और उसे पकड़ लिया। \
             उस रात दोनों ने दीये के पास पतंग को सुखाया।"
        }
    }
}

/// Splits text into sentences, keeping the end mark. Knows `.` `!` `?`
/// and the Devanagari danda `।`.
pub fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        current.push(c);
        if matches!(c, '.' | '!' | '?' | '।') {
            let s = current.trim();
            if !s.is_empty() {
                out.push(s.to_string());
            }
            current.clear();
        }
    }
    let rest = current.trim();
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

/// Splits text into paragraphs at blank lines.
pub fn paragraphs(text: &str) -> Vec<String> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sample_has_three_scenes_and_six_sentences() {
        for l in Language::ALL {
            let text = chapter(l);
            assert_eq!(paragraphs(text).len(), 3, "{l:?}");
            assert_eq!(sentences(text).len(), 6, "{l:?}");
        }
    }

    #[test]
    fn danda_ends_a_sentence() {
        assert_eq!(sentences("एक। दो।"), vec!["एक।", "दो।"]);
        assert_eq!(sentences("no end"), vec!["no end"]);
    }
}
