//! Wake phrase matching on a transcript.
//!
//! The wake phrase is any text, so there is no per-phrase model. The audio
//! gate sends an utterance to llmman for transcription and this matcher
//! decides, from the text alone, whether the utterance starts with the phrase
//! and what follows it. The comparison is forgiving in the ways speech
//! recognition is unreliable: spelling variants ("Mister"/"Mr."), words split
//! or joined differently, and small spelling errors that sound alike.

use rphonetic::DoubleMetaphone;

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeMatch {
    /// The words of the transcript that were taken as the wake phrase.
    pub matched: String,
    /// Everything after the phrase, trimmed. Empty when only the phrase was said.
    pub rest: String,
}

/// The phrase found somewhere in a transcript (for audio that holds more than
/// one utterance, such as a listening window while music plays).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeHit {
    pub matched: String,
    /// The words after the last occurrence of the phrase.
    pub rest: String,
    /// The phrase opens the transcript (leading fillers aside), so someone is
    /// addressing the assistant, as opposed to a phrase found inside other speech.
    pub at_start: bool,
}

#[derive(Debug, Clone)]
pub struct WakeMatcher {
    phrase: String,
    squashed: String,
    words: usize,
}

const FILLERS: &[&str] = &[
    "uh", "um", "uhm", "hmm", "oh", "ah", "er", "so", "well", "and",
];

fn normalise_word(word: &str) -> String {
    let lower: String = word
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect();
    match lower.as_str() {
        "mr" => "mister".to_string(),
        "ok" => "okay".to_string(),
        _ => lower,
    }
}

impl WakeMatcher {
    pub fn new(phrase: &str) -> Result<WakeMatcher> {
        let norm: Vec<String> = phrase
            .split_whitespace()
            .map(normalise_word)
            .filter(|w| !w.is_empty())
            .collect();
        let squashed: String = norm.concat();
        if squashed.chars().count() < 4 {
            return Err(Error::BadWakePhrase(
                phrase.to_string(),
                "it needs at least four letters, or it would wake the app by accident",
            ));
        }
        if norm.len() > 5 {
            return Err(Error::BadWakePhrase(
                phrase.to_string(),
                "it can have at most five words",
            ));
        }
        Ok(WakeMatcher {
            phrase: phrase.trim().to_string(),
            squashed,
            words: norm.len(),
        })
    }

    pub fn phrase(&self) -> &str {
        &self.phrase
    }

    fn max_edits(&self) -> usize {
        self.squashed.chars().count() / 5
    }

    fn close_enough(&self, candidate: &str, strict: bool) -> Option<usize> {
        let dist = strsim::levenshtein(&self.squashed, candidate);
        if strict {
            return (dist <= self.squashed.chars().count() / 7).then_some(dist);
        }
        if dist <= self.max_edits() {
            return Some(dist);
        }
        if self.squashed.chars().count() >= 6 && dist <= self.max_edits() + 2 {
            let dm = DoubleMetaphone::new(Some(32));
            if dm.double_metaphone(&self.squashed).primary()
                == dm.double_metaphone(candidate).primary()
            {
                return Some(dist);
            }
        }
        None
    }

    /// Finds the phrase at the start of `transcript`.
    pub fn find(&self, transcript: &str) -> Option<WakeMatch> {
        let words: Vec<(&str, String)> = transcript
            .split_whitespace()
            .map(|w| (w, normalise_word(w)))
            .filter(|(_, n)| !n.is_empty())
            .collect();
        let mut start = 0;
        while start < words.len() && FILLERS.contains(&words[start].1.as_str()) {
            start += 1;
        }
        let lo = self.words.saturating_sub(1).max(1);
        let hi = self.words + 1;
        let mut best: Option<(usize, usize, usize)> = None;
        for k in lo..=hi {
            if start + k > words.len() {
                break;
            }
            let joined: String = words[start..start + k]
                .iter()
                .map(|(_, n)| n.as_str())
                .collect();
            if let Some(dist) = self.close_enough(&joined, false) {
                let spread = k.abs_diff(self.words);
                let better = match best {
                    None => true,
                    Some((bd, bs, _)) => (dist, spread) < (bd, bs),
                };
                if better {
                    best = Some((dist, spread, k));
                }
            }
        }
        let (_, _, k) = best?;
        let matched = words[start..start + k]
            .iter()
            .map(|(w, _)| *w)
            .collect::<Vec<_>>()
            .join(" ");
        let rest_words: Vec<&str> = words[start + k..].iter().map(|(w, _)| *w).collect();
        let rest = rest_words
            .join(" ")
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '"' && c != '\'')
            .trim()
            .to_string();
        Some(WakeMatch { matched, rest })
    }
}

/// Words that end in a full stop without ending a sentence.
const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "st", "jr", "sr", "vs", "ft", "feat", "prof", "no",
];

/// The first sentence of `rest`, for a command followed by other speech or
/// singing in the same window. Without a sentence end the text is unchanged.
pub fn first_sentence(rest: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for w in rest.split_whitespace() {
        out.push(w);
        let bare = w.trim_end_matches(['"', '\'', ')']);
        let ends = bare.ends_with(['.', '?', '!']);
        let stem = normalise_word(bare);
        if ends && !(bare.ends_with('.') && ABBREVIATIONS.contains(&stem.as_str())) {
            break;
        }
    }
    out.join(" ")
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '"' && c != '\'')
        .trim()
        .to_string()
}

impl WakeMatcher {
    /// Finds the last occurrence of the phrase anywhere in `transcript`. A
    /// match at the start of the transcript is as tolerant as [`find`](Self::find);
    /// a match inside other speech must be exact up to one sound-alike slip in
    /// seven letters, because it is the one that singing or conversation can
    /// produce by chance.
    pub fn find_anywhere(&self, transcript: &str) -> Option<WakeHit> {
        let words: Vec<(&str, String)> = transcript
            .split_whitespace()
            .map(|w| (w, normalise_word(w)))
            .filter(|(_, n)| !n.is_empty())
            .collect();
        let mut first = 0;
        while first < words.len() && FILLERS.contains(&words[first].1.as_str()) {
            first += 1;
        }
        let lo = self.words.saturating_sub(1).max(1);
        let hi = self.words + 1;
        for start in (0..words.len()).rev() {
            let at_start = start <= first;
            let mut best: Option<(usize, usize, usize)> = None;
            for k in lo..=hi {
                if start + k > words.len() {
                    break;
                }
                let joined: String = words[start..start + k]
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .collect();
                if let Some(dist) = self.close_enough(&joined, !at_start) {
                    let spread = k.abs_diff(self.words);
                    if best.is_none_or(|(bd, bs, _)| (dist, spread) < (bd, bs)) {
                        best = Some((dist, spread, k));
                    }
                }
            }
            if let Some((_, _, k)) = best {
                let matched = words[start..start + k]
                    .iter()
                    .map(|(w, _)| *w)
                    .collect::<Vec<_>>()
                    .join(" ");
                let rest = words[start + k..]
                    .iter()
                    .map(|(w, _)| *w)
                    .collect::<Vec<_>>()
                    .join(" ")
                    .trim_matches(|c: char| !c.is_alphanumeric() && c != '"' && c != '\'')
                    .trim()
                    .to_string();
                return Some(WakeHit {
                    matched,
                    rest,
                    at_start,
                });
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rest(phrase: &str, text: &str) -> Option<String> {
        WakeMatcher::new(phrase).unwrap().find(text).map(|m| m.rest)
    }

    #[test]
    fn default_phrase_and_its_spoken_variants() {
        for t in [
            "Mr. Manatee, play Nirvana.",
            "Mister Manatee, play Nirvana",
            "Mr Manatee play Nirvana",
            "mr. manate play Nirvana.",
            "Mister Manaty, play Nirvana",
            "Uh, Mr. Manatee play Nirvana",
            "Mr. Mana tee, play Nirvana",
        ] {
            assert_eq!(
                rest("Mr. Manatee", t).as_deref(),
                Some("play Nirvana"),
                "{t}"
            );
        }
    }

    #[test]
    fn phrase_alone_has_empty_rest() {
        assert_eq!(rest("Mr. Manatee", "Mister Manatee.").as_deref(), Some(""));
    }

    #[test]
    fn other_speech_does_not_wake() {
        for t in [
            "play Nirvana",
            "the weather is nice today",
            "Alexa, play Nirvana",
            "I saw a manatee yesterday",
            "Mr. Smith, play Nirvana",
            "",
            "   ",
        ] {
            assert_eq!(rest("Mr. Manatee", t), None, "{t}");
        }
    }

    #[test]
    fn phrase_must_start_the_utterance() {
        assert_eq!(rest("Mr. Manatee", "please tell Mr. Manatee to play"), None);
    }

    #[test]
    fn presets_wake_on_their_own_words_only() {
        assert_eq!(
            rest("Alexa", "Alexa, play Nirvana").as_deref(),
            Some("play Nirvana")
        );
        assert_eq!(rest("Alexa", "Mr. Manatee, play Nirvana"), None);
        assert_eq!(
            rest("Hey Google", "hey google play something").as_deref(),
            Some("play something")
        );
        assert_eq!(
            rest("OK Google", "Okay Google, play Nirvana").as_deref(),
            Some("play Nirvana")
        );
        assert_eq!(
            rest("OK Google", "OK, Google play Nirvana").as_deref(),
            Some("play Nirvana")
        );
        assert_eq!(
            rest("Hey Siri", "Hey Siri, play Nirvana").as_deref(),
            Some("play Nirvana")
        );
        assert_eq!(
            rest("Computer", "Computer, play Nirvana").as_deref(),
            Some("play Nirvana")
        );
        assert_eq!(rest("Computer", "Hey Siri, play Nirvana"), None);
    }

    #[test]
    fn free_text_phrase() {
        assert_eq!(
            rest("Sunny Lagoon", "Sunny lagoon, play Nirvana").as_deref(),
            Some("play Nirvana")
        );
        assert_eq!(rest("Sunny Lagoon", "Mr. Manatee play Nirvana"), None);
    }

    #[test]
    fn unusable_phrases_are_refused() {
        assert!(WakeMatcher::new("").is_err());
        assert!(WakeMatcher::new("Hi").is_err());
        assert!(WakeMatcher::new("one two three four five six").is_err());
    }

    fn any(phrase: &str, text: &str) -> Option<(String, bool)> {
        WakeMatcher::new(phrase)
            .unwrap()
            .find_anywhere(text)
            .map(|h| (h.rest, h.at_start))
    }

    #[test]
    fn the_phrase_is_found_inside_other_speech_and_the_last_one_counts() {
        assert_eq!(
            any(
                "Mr. Manatee",
                "And then she told me it would rain. Mister Manatee, pause. We are going to take a break."
            ),
            Some(("pause. We are going to take a break".into(), false))
        );
        assert_eq!(
            any(
                "Mr. Manatee",
                "Mister Manatee, play Nirvana. Mr Manatee, pause."
            ),
            Some(("pause".into(), false))
        );
        assert_eq!(
            any("Mr. Manatee", "Mr. Manatee, play Nirvana."),
            Some(("play Nirvana".into(), true))
        );
        assert_eq!(any("Mr. Manatee", "la la la oh baby"), None);
    }

    #[test]
    fn a_match_inside_other_speech_is_stricter_than_at_the_start() {
        assert!(any("Mr. Manatee", "Mr. Manity, pause").is_some());
        assert_eq!(any("Mr. Manatee", "so she said Mister Manity pause"), None);
        assert!(any("Mr. Manatee", "so she said Mister Manate pause").is_some());
        assert_eq!(any("Alexa", "I met Alex yesterday"), None);
        assert!(any("Alexa", "I met Alexa yesterday").is_some());
    }

    #[test]
    fn first_sentence_cuts_trailing_speech_but_not_abbreviations() {
        assert_eq!(
            first_sentence("play Nirvana. We are going to take a break"),
            "play Nirvana"
        );
        assert_eq!(first_sentence("pause"), "pause");
        assert_eq!(first_sentence("play Dr. Dre. And then"), "play Dr. Dre");
        assert_eq!(
            first_sentence("what is playing? Because"),
            "what is playing"
        );
        assert_eq!(
            first_sentence("set the volume to 40 percent, and then she left"),
            "set the volume to 40 percent, and then she left"
        );
    }
}
