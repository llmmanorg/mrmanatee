//! The intent model. A transcript becomes a typed [`Intent`] through a
//! catalog of skills. Only one skill exists (playing music); the catalog
//! builds the llmman prompt and the JSON schema from whatever skills it is
//! given, so another skill is one more `Skill` implementation.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlayRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Song,
    Album,
    Playlist,
    Artist,
    Unstructured,
}

impl PlayRequest {
    pub fn is_empty(&self) -> bool {
        self.artist.is_none()
            && self.song.is_none()
            && self.album.is_none()
            && self.playlist.is_none()
            && self.query.is_none()
    }

    pub fn kind(&self) -> MediaKind {
        if self.song.is_some() {
            MediaKind::Song
        } else if self.album.is_some() {
            MediaKind::Album
        } else if self.playlist.is_some() {
            MediaKind::Playlist
        } else if self.artist.is_some() {
            MediaKind::Artist
        } else {
            MediaKind::Unstructured
        }
    }

    /// The words a search page or search API is given.
    pub fn search_text(&self) -> String {
        [
            &self.song,
            &self.album,
            &self.playlist,
            &self.artist,
            &self.query,
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "skill")]
#[non_exhaustive]
pub enum Intent {
    #[serde(rename = "music.play")]
    Play(PlayRequest),
    /// Anything the assistant cannot do. `transcript` is what was heard.
    #[serde(rename = "none")]
    Unsupported { transcript: String },
}

/// One thing the assistant can do.
pub trait Skill: Send + Sync {
    fn id(&self) -> &'static str;
    /// One or two sentences for the prompt.
    fn describe(&self) -> &'static str;
    /// Slot names this skill reads from the model output.
    fn slots(&self) -> &'static [&'static str];
    /// Worked examples: (spoken command, JSON output) for the prompt.
    fn examples(&self) -> Vec<(&'static str, Value)>;
    fn build(&self, slots: &Map<String, Value>, transcript: &str) -> Intent;
}

pub struct MusicPlaySkill;

fn slot(map: &Map<String, Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
        .map(str::to_string)
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|w| w.replace('\'', "").to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

/// A slot value is kept only when each of its words was said in the command
/// (allowing one letter of difference in longer words). A small model that
/// invents an album or a song the user never named is corrected here, and a
/// word the model misspelled is replaced by the word that was said.
fn ground(value: &str, said: &[(String, String)]) -> Option<String> {
    let words = tokens(value);
    if words.is_empty() {
        return None;
    }
    let mut fixed = Vec::new();
    let mut changed = false;
    for w in &words {
        if said.iter().any(|(n, _)| n == w) {
            fixed.push(w.clone());
            continue;
        }
        let near = said
            .iter()
            .find(|(n, _)| w.chars().count() >= 5 && strsim::levenshtein(n, w) <= 1)?;
        fixed.push(near.1.clone());
        changed = true;
    }
    Some(if changed {
        fixed.join(" ")
    } else {
        value.to_string()
    })
}

fn said_words(text: &str) -> Vec<(String, String)> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .map(|w| (w.replace('\'', "").to_lowercase(), w.to_string()))
        .collect()
}

const LEAD_WORDS: &[&str] = &[
    "please",
    "can",
    "could",
    "would",
    "you",
    "will",
    "play",
    "put",
    "on",
    "some",
    "me",
    "the",
    "music",
    "something",
    "by",
    "from",
    "hey",
    "now",
    "start",
    "a",
    "to",
    "listen",
    "i",
    "want",
    "like",
    "wanna",
];

impl Skill for MusicPlaySkill {
    fn id(&self) -> &'static str {
        "music.play"
    }

    fn describe(&self) -> &'static str {
        "play music in YouTube Music. Slots: artist (band or singer), song (title), album, \
         playlist, query (anything else to search for, such as a genre or a mood)."
    }

    fn slots(&self) -> &'static [&'static str] {
        &["artist", "song", "album", "playlist", "query"]
    }

    fn examples(&self) -> Vec<(&'static str, Value)> {
        vec![
            (
                "play Nirvana",
                json!({"skill":"music.play","artist":"Nirvana","song":null,"album":null,"playlist":null,"query":null}),
            ),
            (
                "play Bohemian Rhapsody by Queen",
                json!({"skill":"music.play","artist":"Queen","song":"Bohemian Rhapsody","album":null,"playlist":null,"query":null}),
            ),
            (
                "play the album Rumours by Fleetwood Mac",
                json!({"skill":"music.play","artist":"Fleetwood Mac","song":null,"album":"Rumours","playlist":null,"query":null}),
            ),
            (
                "play my workout playlist",
                json!({"skill":"music.play","artist":null,"song":null,"album":null,"playlist":"workout","query":null}),
            ),
            (
                "play some relaxing jazz",
                json!({"skill":"music.play","artist":null,"song":null,"album":null,"playlist":null,"query":"relaxing jazz"}),
            ),
            (
                "what is the weather like",
                json!({"skill":"none","artist":null,"song":null,"album":null,"playlist":null,"query":null}),
            ),
        ]
    }

    fn build(&self, slots: &Map<String, Value>, transcript: &str) -> Intent {
        let heard = said_words(transcript);
        let pick = |k: &str| slot(slots, k).and_then(|v| ground(&v, &heard));
        let mut req = PlayRequest {
            artist: pick("artist"),
            song: pick("song"),
            album: pick("album"),
            playlist: pick("playlist"),
            query: pick("query"),
        };
        if req.is_empty() {
            let rest: Vec<&str> = transcript
                .split_whitespace()
                .skip_while(|w| {
                    let t = tokens(w);
                    t.is_empty() || LEAD_WORDS.contains(&t[0].as_str())
                })
                .collect();
            if !rest.is_empty() {
                req.query = Some(
                    rest.join(" ")
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .to_string(),
                );
            }
        }
        Intent::Play(req)
    }
}

pub struct IntentCatalog {
    skills: Vec<Box<dyn Skill>>,
}

impl Default for IntentCatalog {
    fn default() -> Self {
        IntentCatalog::new(vec![Box::new(MusicPlaySkill)])
    }
}

impl IntentCatalog {
    pub fn new(skills: Vec<Box<dyn Skill>>) -> Self {
        IntentCatalog { skills }
    }

    fn slot_names(&self) -> Vec<&'static str> {
        let mut names = vec![];
        for s in &self.skills {
            for n in s.slots() {
                if !names.contains(n) {
                    names.push(*n);
                }
            }
        }
        names
    }

    /// JSON schema for llmman's `response_format`. Every property is required
    /// and nullable so that the output is one flat object.
    pub fn schema(&self) -> Value {
        let mut ids: Vec<Value> = self.skills.iter().map(|s| json!(s.id())).collect();
        ids.push(json!("none"));
        let mut props = Map::new();
        props.insert("skill".into(), json!({"type":"string","enum":ids}));
        let mut required = vec![json!("skill")];
        for n in self.slot_names() {
            props.insert(n.into(), json!({"type":["string","null"]}));
            required.push(json!(n));
        }
        json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
    }

    pub fn system_prompt(&self) -> String {
        let mut p = String::from(
            "You turn one spoken command, already transcribed, into a JSON object.\n\
             Skills:\n",
        );
        for s in &self.skills {
            p.push_str(&format!("- {}: {}\n", s.id(), s.describe()));
        }
        p.push_str(
            "- none: the command is not a request for any skill above.\n\
             Rules:\n\
             - Copy words from the command only. Never invent names, titles or albums.\n\
             - Use null for every slot the command does not state.\n\
             - Output the JSON object and nothing else.\n\
             Examples:\n",
        );
        for s in &self.skills {
            for (said, out) in s.examples() {
                p.push_str(&format!("Command: {said}\nJSON: {out}\n"));
            }
        }
        p
    }

    /// Turns the model's JSON text plus the transcript into an intent.
    pub fn interpret(&self, model_output: &str, transcript: &str) -> Result<Intent> {
        let start = model_output.find('{');
        let end = model_output.rfind('}');
        let body = match (start, end) {
            (Some(s), Some(e)) if e > s => &model_output[s..=e],
            _ => {
                return Err(Error::LlmmanProtocol {
                    what: "chat completion",
                    reason: format!("no JSON object in {model_output:?}"),
                })
            }
        };
        let value: Value = serde_json::from_str(body).map_err(|e| Error::LlmmanProtocol {
            what: "chat completion",
            reason: e.to_string(),
        })?;
        let obj = value.as_object().ok_or_else(|| Error::LlmmanProtocol {
            what: "chat completion",
            reason: "the JSON is not an object".into(),
        })?;
        let id = obj.get("skill").and_then(Value::as_str).unwrap_or("none");
        match self.skills.iter().find(|s| s.id() == id) {
            Some(skill) => Ok(skill.build(obj, transcript)),
            None => Ok(Intent::Unsupported {
                transcript: transcript.to_string(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interp(out: &str, said: &str) -> Intent {
        IntentCatalog::default().interpret(out, said).unwrap()
    }

    #[test]
    fn artist_only() {
        let i = interp(
            r#"{"skill":"music.play","artist":"Nirvana","song":null,"album":null,"playlist":null,"query":null}"#,
            "play Nirvana",
        );
        assert_eq!(
            i,
            Intent::Play(PlayRequest {
                artist: Some("Nirvana".into()),
                ..Default::default()
            })
        );
    }

    #[test]
    fn invented_slots_are_dropped() {
        let i = interp(
            r#"{"skill":"music.play","album":"The Bends","artist":"Nirvana","playlist":"Nirvana","query":"Nirvana","song":"In the End"}"#,
            "play Nirvana",
        );
        let Intent::Play(p) = i else { panic!() };
        assert_eq!(p.artist.as_deref(), Some("Nirvana"));
        assert_eq!(p.album, None);
        assert_eq!(p.song, None);
    }

    #[test]
    fn a_misspelled_word_is_replaced_by_the_word_that_was_said() {
        let i = interp(
            r#"{"skill":"music.play","artist":"Imagin","song":null,"album":null,"playlist":null,"query":null}"#,
            "play Imagine",
        );
        let Intent::Play(p) = i else { panic!() };
        assert_eq!(p.artist.as_deref(), Some("Imagine"));
    }

    #[test]
    fn empty_model_answer_falls_back_to_the_words_after_play() {
        let i = interp(
            r#"{"skill":"music.play","artist":null,"song":null,"album":null,"playlist":null,"query":null}"#,
            "Please play Smells Like Teen Spirit.",
        );
        let Intent::Play(p) = i else { panic!() };
        assert_eq!(p.query.as_deref(), Some("Smells Like Teen Spirit"));
    }

    #[test]
    fn unsupported_and_unknown_skills() {
        let i = interp(r#"{"skill":"none"}"#, "what time is it");
        assert!(matches!(i, Intent::Unsupported { .. }));
        let i = interp(r#"{"skill":"lights.on"}"#, "turn on the lights");
        assert!(matches!(i, Intent::Unsupported { .. }));
    }

    #[test]
    fn tolerates_text_around_the_json_and_rejects_garbage() {
        let i = interp(r#"Sure! {"skill":"none"} done"#, "x");
        assert!(matches!(i, Intent::Unsupported { .. }));
        assert!(IntentCatalog::default().interpret("no json", "x").is_err());
        assert!(IntentCatalog::default().interpret("[1]", "x").is_err());
    }

    #[test]
    fn schema_and_prompt_come_from_the_catalog() {
        let c = IntentCatalog::default();
        let s = c.schema();
        assert_eq!(
            s["properties"]["skill"]["enum"],
            json!(["music.play", "none"])
        );
        assert_eq!(s["required"].as_array().unwrap().len(), 6);
        assert!(c.system_prompt().contains("music.play"));
    }

    #[test]
    fn search_text_and_kind() {
        let p = PlayRequest {
            artist: Some("Queen".into()),
            song: Some("Bohemian Rhapsody".into()),
            ..Default::default()
        };
        assert_eq!(p.search_text(), "Bohemian Rhapsody Queen");
        assert_eq!(p.kind(), MediaKind::Song);
    }

    #[test]
    fn intent_serialises_with_a_skill_tag() {
        let v = serde_json::to_value(Intent::Play(PlayRequest {
            artist: Some("Nirvana".into()),
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(v, json!({"skill":"music.play","artist":"Nirvana"}));
    }
}
