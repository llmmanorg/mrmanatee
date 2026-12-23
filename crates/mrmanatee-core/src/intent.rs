//! The intent model. A transcript becomes a typed [`Intent`] through a
//! catalog of skills. Two skills exist (playing music and controlling the
//! player that is running); the catalog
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

/// A command for the player that is already running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Transport {
    Pause,
    Resume,
    Stop,
    Next,
    Previous,
    VolumeUp,
    VolumeDown,
    /// `level` is a percentage; `None` when the user gave none.
    SetVolume {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
    },
    Mute,
    Unmute,
    WhatsPlaying,
}

impl Transport {
    pub fn from_name(name: &str) -> Option<Transport> {
        let n = name.trim().to_lowercase().replace(['-', ' '], "_");
        Some(match n.as_str() {
            "pause" => Transport::Pause,
            "resume" | "play" | "continue" | "unpause" => Transport::Resume,
            "stop" => Transport::Stop,
            "next" | "skip" => Transport::Next,
            "previous" | "back" | "prev" => Transport::Previous,
            "volume_up" | "louder" => Transport::VolumeUp,
            "volume_down" | "quieter" | "softer" => Transport::VolumeDown,
            "set_volume" | "volume" => Transport::SetVolume { level: None },
            "mute" => Transport::Mute,
            "unmute" => Transport::Unmute,
            "whats_playing" | "what_is_playing" | "now_playing" => Transport::WhatsPlaying,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "skill")]
#[non_exhaustive]
pub enum Intent {
    #[serde(rename = "music.play")]
    Play(PlayRequest),
    #[serde(rename = "playback.control")]
    Control(Transport),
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
        "play music in the embedded YouTube player. Slots: artist (band or singer), song (title), album, \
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

pub struct PlaybackSkill;

/// Words that can express each player command (a spoken word matches when it
/// is the cue or, for cues of four letters or more, starts with it).
fn cues(t: &Transport) -> &'static [&'static str] {
    match t {
        Transport::Pause => &["pause", "hold", "wait"],
        Transport::Resume => &[
            "resume", "continue", "keep", "unpause", "play", "go", "start", "carry",
        ],
        Transport::Stop => &["stop", "halt", "end", "finish", "quit", "enough"],
        Transport::Next => &["next", "skip", "forward", "another", "change"],
        Transport::Previous => &[
            "previous", "last", "back", "before", "prior", "again", "repeat",
        ],
        Transport::VolumeUp => &[
            "volume", "louder", "up", "increase", "raise", "higher", "loud", "turn", "boost",
        ],
        Transport::VolumeDown => &[
            "volume", "quieter", "down", "lower", "softer", "decrease", "quiet", "reduce", "turn",
        ],
        Transport::SetVolume { .. } => &["volume", "sound", "loudness", "level"],
        Transport::Mute => &["mute", "silence", "silent", "quiet", "shut"],
        Transport::Unmute => &["unmute", "sound", "unmuted", "audio", "back"],
        Transport::WhatsPlaying => &[
            "playing",
            "song",
            "track",
            "music",
            "this",
            "listening",
            "hearing",
            "tune",
            "artist",
        ],
    }
}

fn said_cue(t: &Transport, transcript: &str) -> bool {
    let cues = cues(t);
    tokens(transcript).iter().any(|w| {
        cues.iter()
            .any(|c| w == c || (c.len() >= 4 && w.starts_with(c)))
    })
}

const ALL_TRANSPORTS: [Transport; 11] = [
    Transport::Pause,
    Transport::Resume,
    Transport::Stop,
    Transport::Next,
    Transport::Previous,
    Transport::VolumeUp,
    Transport::VolumeDown,
    Transport::SetVolume { level: None },
    Transport::Mute,
    Transport::Unmute,
    Transport::WhatsPlaying,
];

/// A cheap check, before any model is asked, that the first words of `text`
/// could be a request this assistant handles: a music request or a word that
/// can mean a player command. Used for a wake phrase found inside other
/// speech, where the words after it may be a song's lyrics.
pub fn looks_like_command(text: &str) -> bool {
    const PLAY: &[&str] = &["play", "put", "listen", "queue", "shuffle", "start"];
    let head: Vec<String> = tokens(text).into_iter().take(6).collect();
    if head.iter().any(|w| PLAY.contains(&w.as_str())) {
        return true;
    }
    let joined = head.join(" ");
    ALL_TRANSPORTS.iter().any(|t| said_cue(t, &joined))
}

const NUMBER_WORDS: &[(&str, u32)] = &[
    ("zero", 0),
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("thirteen", 13),
    ("fourteen", 14),
    ("fifteen", 15),
    ("sixteen", 16),
    ("seventeen", 17),
    ("eighteen", 18),
    ("nineteen", 19),
    ("twenty", 20),
    ("thirty", 30),
    ("forty", 40),
    ("fifty", 50),
    ("sixty", 60),
    ("seventy", 70),
    ("eighty", 80),
    ("ninety", 90),
];

/// A spoken or written volume level: "30", "30%", "forty five", "half",
/// "maximum". Clamped to 0..=100.
pub fn parse_level(text: &str) -> Option<u8> {
    let words = tokens(text);
    let mut total: Option<u32> = None;
    for w in &words {
        let digits: String = w.chars().filter(char::is_ascii_digit).collect();
        if !digits.is_empty() && digits.len() == w.trim_end_matches('%').len() {
            return Some(digits.parse::<u32>().ok()?.min(100) as u8);
        }
        if let Some((_, v)) = NUMBER_WORDS.iter().find(|(n, _)| n == w) {
            total = Some(total.unwrap_or(0) + v);
        } else if w == "hundred" {
            total = Some(100);
        } else if w == "half" {
            return Some(50);
        } else if w == "max" || w == "maximum" || w == "full" {
            return Some(100);
        }
    }
    total.map(|t| t.min(100) as u8)
}

impl Skill for PlaybackSkill {
    fn id(&self) -> &'static str {
        "playback.control"
    }

    fn describe(&self) -> &'static str {
        "control the music that is already playing. Slot command is one of: pause, resume, \
         stop, next, previous, volume_up, volume_down, set_volume, mute, unmute, \
         whats_playing. Slot level is the volume number for set_volume."
    }

    fn slots(&self) -> &'static [&'static str] {
        &["command", "level"]
    }

    fn examples(&self) -> Vec<(&'static str, Value)> {
        let c = |command: &str, level: Option<&str>| json!({"skill":"playback.control","command":command,"level":level});
        vec![
            ("pause the music", c("pause", None)),
            // A recogniser may write the command in another tense.
            ("paused the music", c("pause", None)),
            ("keep going", c("resume", None)),
            ("keep playing", c("resume", None)),
            ("stop", c("stop", None)),
            ("skip this song", c("next", None)),
            ("go back to the last one", c("previous", None)),
            ("turn it up", c("volume_up", None)),
            ("quieter please", c("volume_down", None)),
            ("set the volume to forty", c("set_volume", Some("forty"))),
            ("mute", c("mute", None)),
            ("unmute", c("unmute", None)),
            ("what is playing", c("whats_playing", None)),
        ]
    }

    fn build(&self, slots: &Map<String, Value>, transcript: &str) -> Intent {
        let unsupported = || Intent::Unsupported {
            transcript: transcript.to_string(),
        };
        let Some(mut t) = slot(slots, "command").and_then(|c| Transport::from_name(&c)) else {
            return unsupported();
        };
        // A small model sometimes answers "turn off the kitchen lights" with
        // mute. A player command is accepted only when the command contains a
        // word that can mean it.
        if !said_cue(&t, transcript) {
            return unsupported();
        }
        if let Transport::SetVolume { level } = &mut t {
            *level = slot(slots, "level")
                .and_then(|l| parse_level(&l))
                .or_else(|| parse_level(transcript));
        }
        Intent::Control(t)
    }
}

pub struct IntentCatalog {
    skills: Vec<Box<dyn Skill>>,
}

impl Default for IntentCatalog {
    fn default() -> Self {
        IntentCatalog::new(vec![Box::new(MusicPlaySkill), Box::new(PlaybackSkill)])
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
        let names = self.slot_names();
        for s in &self.skills {
            for (said, out) in s.examples() {
                let mut full = Map::new();
                if let Some(o) = out.as_object() {
                    full.insert(
                        "skill".into(),
                        o.get("skill").cloned().unwrap_or(Value::Null),
                    );
                    for n in &names {
                        full.insert((*n).into(), o.get(*n).cloned().unwrap_or(Value::Null));
                    }
                }
                p.push_str(&format!("Command: {said}\nJSON: {}\n", Value::Object(full)));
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
            json!(["music.play", "playback.control", "none"])
        );
        assert_eq!(s["required"].as_array().unwrap().len(), 8);
        assert!(c.system_prompt().contains("music.play"));
    }

    fn control(command: &str, level: Option<&str>, said: &str) -> Intent {
        let out = json!({"skill":"playback.control","command":command,"level":level});
        interp(&out.to_string(), said)
    }

    #[test]
    fn every_transport_command_is_understood() {
        for (name, said, want) in [
            ("pause", "pause the music", Transport::Pause),
            ("resume", "resume", Transport::Resume),
            ("stop", "stop", Transport::Stop),
            ("next", "next song", Transport::Next),
            ("previous", "previous song", Transport::Previous),
            ("volume_up", "turn the volume up", Transport::VolumeUp),
            ("volume_down", "turn the volume down", Transport::VolumeDown),
            ("mute", "mute", Transport::Mute),
            ("unmute", "unmute", Transport::Unmute),
            ("whats_playing", "what is playing", Transport::WhatsPlaying),
        ] {
            assert_eq!(control(name, None, said), Intent::Control(want), "{name}");
        }
    }

    #[test]
    fn set_volume_takes_the_level_from_the_slot_or_the_transcript() {
        assert_eq!(
            control("set_volume", Some("forty"), "set the volume to forty"),
            Intent::Control(Transport::SetVolume { level: Some(40) })
        );
        assert_eq!(
            control("set_volume", None, "volume 25 percent"),
            Intent::Control(Transport::SetVolume { level: Some(25) })
        );
        assert_eq!(
            control("set_volume", None, "set the volume to sixty five"),
            Intent::Control(Transport::SetVolume { level: Some(65) })
        );
        assert_eq!(
            control("set_volume", None, "set the volume"),
            Intent::Control(Transport::SetVolume { level: None })
        );
        assert_eq!(
            control("set_volume", Some("250"), "set the volume"),
            Intent::Control(Transport::SetVolume { level: Some(100) })
        );
    }

    #[test]
    fn an_unknown_control_command_is_unsupported() {
        assert!(matches!(
            control("dance", None, "dance"),
            Intent::Unsupported { .. }
        ));
    }

    #[test]
    fn a_player_command_needs_a_word_that_can_mean_it() {
        // A small model's wrong guesses for things that are not about the player.
        for (command, said) in [
            ("mute", "turn off the kitchen lights"),
            ("whats_playing", "what is the weather like today"),
            ("set_volume", "set a timer for ten minutes"),
            ("next", "what is the capital of France"),
        ] {
            assert!(
                matches!(
                    control(command, Some("10"), said),
                    Intent::Unsupported { .. }
                ),
                "{said}"
            );
        }
        for (command, said) in [
            ("mute", "mutes"),
            ("pause", "pause the music"),
            ("resume", "keep going"),
            ("next", "skip this one"),
            ("whats_playing", "what is playing"),
            ("volume_down", "turn it down"),
            ("volume_up", "louder please"),
            ("previous", "go back"),
        ] {
            assert!(
                matches!(control(command, None, said), Intent::Control(_)),
                "{said}"
            );
        }
    }

    #[test]
    fn words_that_cannot_be_a_request_are_told_from_ones_that_can() {
        for t in [
            "play Nirvana",
            "pause",
            "skip to the next song",
            "turn the volume up",
            "can you please play some jazz",
            "what is playing right now",
        ] {
            assert!(looks_like_command(t), "{t}");
        }
        for t in [
            "swimming in the bay with the sun",
            "is a big fish in the sea",
            "said she would be late tomorrow morning",
            "",
        ] {
            assert!(!looks_like_command(t), "{t}");
        }
    }

    #[test]
    fn levels_parse_from_words_and_digits() {
        assert_eq!(parse_level("30%"), Some(30));
        assert_eq!(parse_level("half"), Some(50));
        assert_eq!(parse_level("maximum"), Some(100));
        assert_eq!(parse_level("twenty"), Some(20));
        assert_eq!(parse_level("loud"), None);
    }

    #[test]
    fn transport_serialises_with_command_and_level() {
        let v = serde_json::to_value(Intent::Control(Transport::SetVolume { level: Some(30) }))
            .unwrap();
        assert_eq!(
            v,
            json!({"skill":"playback.control","command":"set_volume","level":30})
        );
    }

    #[test]
    fn the_prompt_lists_every_slot_in_every_example() {
        let p = IntentCatalog::default().system_prompt();
        assert!(p.contains("\"command\":\"pause\""));
        assert!(p.contains("\"command\":null"));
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
