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

    fn close_enough(&self, candidate: &str) -> Option<usize> {
        let dist = strsim::levenshtein(&self.squashed, candidate);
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
            if let Some(dist) = self.close_enough(&joined) {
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
}
