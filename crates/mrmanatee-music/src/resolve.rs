use mrmanatee_core::config::{MusicConfig, PlaybackMode};
use mrmanatee_core::intent::MediaKind;
use mrmanatee_core::{Action, HandoffSource, Intent, Platform, PlayRequest, Resolution, Say};
use url::Url;

use crate::youtube::{YoutubeApi, YoutubeHit};
use crate::{YTM_ANDROID_PACKAGE, YTM_ORIGIN};

pub fn search_url(text: &str) -> String {
    let mut u = Url::parse(&format!("{YTM_ORIGIN}/search")).expect("static url");
    u.query_pairs_mut().append_pair("q", text);
    u.into()
}

fn hit_url(hit: &YoutubeHit) -> String {
    let mut u;
    match hit {
        YoutubeHit::Video(id) => {
            u = Url::parse(&format!("{YTM_ORIGIN}/watch")).expect("static url");
            u.query_pairs_mut().append_pair("v", id);
        }
        YoutubeHit::Playlist(id) => {
            u = Url::parse(&format!("{YTM_ORIGIN}/playlist")).expect("static url");
            u.query_pairs_mut().append_pair("list", id);
        }
    }
    u.into()
}

fn focus(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Song => "song",
        MediaKind::Album => "album",
        MediaKind::Playlist => "playlist",
        MediaKind::Artist => "artist",
        MediaKind::Unstructured => "unstructured",
    }
}

const ONLY_MUSIC: &str =
    "I can only play music for now. Try asking me to play an artist or a song.";
const WHAT_TO_PLAY: &str =
    "What would you like to hear? Say an artist, a song, an album or a playlist.";

pub const PROVIDER: &str = "youtube";
pub const NO_KEY: &str = "No YouTube API key is set, so I cannot search for music to play here. \
    I opened a YouTube Music search instead. Add a key under Settings, YouTube Data API key.";
pub const NO_TERMS: &str = "Please accept the YouTube terms once in the Mr. Manatee settings \
    before I play music in the page.";

pub struct Resolver {
    platform: Platform,
    api: Option<YoutubeApi>,
    mode: PlaybackMode,
    terms_accepted: bool,
    queue_size: u8,
}

impl Resolver {
    pub fn new(platform: Platform, music: &MusicConfig) -> Resolver {
        Resolver {
            platform,
            api: music
                .youtube_api_key
                .as_deref()
                .map(|k| match &music.youtube_api_base {
                    Some(base) => YoutubeApi::with_base(k, base),
                    None => YoutubeApi::new(k),
                }),
            mode: music.playback,
            terms_accepted: music.terms_accepted,
            queue_size: music.queue_size,
        }
    }

    /// For tests that serve fixtures: embedded playback, terms accepted.
    pub fn with_api(platform: Platform, api: Option<YoutubeApi>) -> Resolver {
        Resolver {
            platform,
            api,
            mode: PlaybackMode::Embedded,
            terms_accepted: true,
            queue_size: 10,
        }
    }

    pub fn handoff(mut self) -> Resolver {
        self.mode = PlaybackMode::Handoff;
        self
    }

    pub fn terms_accepted(mut self, yes: bool) -> Resolver {
        self.terms_accepted = yes;
        self
    }

    pub async fn resolve(&self, transcript: Option<&str>, intent: Intent) -> Resolution {
        let transcript = transcript.map(str::to_string);
        let mut say = None;
        let (action, source, note) = match &intent {
            Intent::Play(req) if req.is_empty() => (
                Action::Reply {
                    text: WHAT_TO_PLAY.into(),
                },
                None,
                None,
            ),
            Intent::Play(req) if self.mode == PlaybackMode::Embedded => {
                self.play_embedded(req, &mut say).await
            }
            Intent::Play(req) => self.play(req).await,
            Intent::Control(command) => (Action::Transport { command: *command }, None, None),
            _ => (
                Action::Reply {
                    text: ONLY_MUSIC.into(),
                },
                None,
                None,
            ),
        };
        Resolution {
            transcript,
            intent,
            action,
            source,
            platform: self.platform,
            note,
            say,
            dry_run: false,
        }
    }

    /// Embedded playback: one `search.list` call, a queue from the results.
    /// Without a key, or when the call fails, falls back to the hand-off and
    /// says why.
    async fn play_embedded(
        &self,
        req: &PlayRequest,
        say: &mut Option<Say>,
    ) -> (Action, Option<HandoffSource>, Option<String>) {
        let text = req.search_text();
        // The hand-off uses neither the embedded player nor the Data API, so a
        // missing key is reported first, whether or not the terms were accepted.
        let Some(api) = &self.api else {
            let (action, source, _) = self.play(req).await;
            *say = Some(Say::attention(NO_KEY));
            return (action, source, Some(NO_KEY.into()));
        };
        if !self.terms_accepted {
            *say = Some(Say::attention(NO_TERMS));
            return (
                Action::Reply {
                    text: NO_TERMS.into(),
                },
                None,
                None,
            );
        }
        match api.search_playable(&text, self.queue_size).await {
            Ok(items) if !items.is_empty() => (
                Action::PlayQueue {
                    provider: PROVIDER.into(),
                    query: text,
                    items,
                },
                Some(HandoffSource::YoutubeDataApi),
                None,
            ),
            Ok(_) => {
                let msg = format!("I could not find anything playable for {text}.");
                *say = Some(Say::error(msg.clone()));
                (Action::Reply { text: msg }, None, None)
            }
            Err(e) => {
                let (action, source, _) = self.play(req).await;
                let msg = format!("{e}. I opened a YouTube Music search instead.");
                *say = Some(Say::error(msg.clone()));
                (action, source, Some(msg))
            }
        }
    }

    async fn play(&self, req: &PlayRequest) -> (Action, Option<HandoffSource>, Option<String>) {
        let text = req.search_text();
        let kind = req.kind();
        let mut note = None;
        if let Some(api) = &self.api {
            match api.find(kind, &text).await {
                Ok(Some(hit)) => {
                    return (
                        Action::OpenUrl { url: hit_url(&hit) },
                        Some(HandoffSource::YoutubeDataApi),
                        None,
                    )
                }
                Ok(None) => {
                    note = Some(
                        "The YouTube Data API found nothing; a search page is opened.".to_string(),
                    )
                }
                Err(e) => note = Some(format!("{e}; a search page is opened instead.")),
            }
        }
        let url = search_url(&text);
        let action = match self.platform {
            Platform::Android => Action::AndroidPlayFromSearch {
                package: YTM_ANDROID_PACKAGE.into(),
                media_focus: focus(kind).into(),
                query: text,
                artist: req.artist.clone(),
                album: req.album.clone(),
                title: req.song.clone(),
                playlist: req.playlist.clone(),
                fallback_url: url,
            },
            _ => Action::OpenUrl { url },
        };
        (action, Some(HandoffSource::SearchPage), note)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn handoff_cfg() -> MusicConfig {
        MusicConfig {
            playback: PlaybackMode::Handoff,
            ..Default::default()
        }
    }

    fn artist(name: &str) -> Intent {
        Intent::Play(PlayRequest {
            artist: Some(name.into()),
            ..Default::default()
        })
    }

    #[tokio::test]
    async fn desktop_without_a_key_opens_a_search_page() {
        let r = Resolver::new(Platform::Desktop, &handoff_cfg())
            .resolve(Some("play Nirvana"), artist("Nirvana"))
            .await;
        assert_eq!(
            r.action,
            Action::OpenUrl {
                url: "https://music.youtube.com/search?q=Nirvana".into()
            }
        );
        assert_eq!(r.source, Some(HandoffSource::SearchPage));
    }

    #[tokio::test]
    async fn search_text_is_url_encoded() {
        let i = Intent::Play(PlayRequest {
            song: Some("Smells Like Teen Spirit".into()),
            artist: Some("Nirvana & Co".into()),
            ..Default::default()
        });
        let r = Resolver::new(Platform::Ios, &handoff_cfg())
            .resolve(None, i)
            .await;
        assert_eq!(
            r.action,
            Action::OpenUrl {
                url: "https://music.youtube.com/search?q=Smells+Like+Teen+Spirit+Nirvana+%26+Co"
                    .into()
            }
        );
    }

    #[tokio::test]
    async fn android_without_a_key_uses_the_play_from_search_intent() {
        let r = Resolver::new(Platform::Android, &handoff_cfg())
            .resolve(None, artist("Nirvana"))
            .await;
        match r.action {
            Action::AndroidPlayFromSearch {
                package,
                media_focus,
                query,
                artist,
                fallback_url,
                ..
            } => {
                assert_eq!(package, "com.google.android.apps.youtube.music");
                assert_eq!(media_focus, "artist");
                assert_eq!(query, "Nirvana");
                assert_eq!(artist.as_deref(), Some("Nirvana"));
                assert_eq!(fallback_url, "https://music.youtube.com/search?q=Nirvana");
            }
            other => panic!("{other:?}"),
        }
    }

    // The JSON below is a fixture written for this test; it is not a recorded
    // answer of the live service.
    #[tokio::test]
    async fn with_a_key_the_api_hit_becomes_a_watch_url() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/search"))
            .and(query_param("key", "fixture-key"))
            .and(query_param("videoCategoryId", "10"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"items":[{"id":{"kind":"youtube#video","videoId":"FIXTURE_ID"}}]}),
            ))
            .expect(1)
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("fixture-key", &s.uri());
        let r = Resolver::with_api(Platform::Desktop, Some(api))
            .handoff()
            .resolve(None, artist("Nirvana"))
            .await;
        assert_eq!(
            r.action,
            Action::OpenUrl {
                url: "https://music.youtube.com/watch?v=FIXTURE_ID".into()
            }
        );
        assert_eq!(r.source, Some(HandoffSource::YoutubeDataApi));
    }

    #[tokio::test]
    async fn albums_and_playlists_search_for_playlists() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(query_param("type", "playlist"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"items":[{"id":{"kind":"youtube#playlist","playlistId":"PL_FIXTURE"}}]}),
            ))
            .expect(1)
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("k", &s.uri());
        let i = Intent::Play(PlayRequest {
            album: Some("Rumours".into()),
            ..Default::default()
        });
        let r = Resolver::with_api(Platform::Desktop, Some(api))
            .handoff()
            .resolve(None, i)
            .await;
        assert_eq!(
            r.action,
            Action::OpenUrl {
                url: "https://music.youtube.com/playlist?list=PL_FIXTURE".into()
            }
        );
    }

    #[tokio::test]
    async fn api_failure_falls_back_to_the_search_page_with_a_note() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(json!({"error":{"message":"quota exceeded fixture"}})),
            )
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("k", &s.uri());
        let r = Resolver::with_api(Platform::Desktop, Some(api))
            .handoff()
            .resolve(None, artist("Nirvana"))
            .await;
        assert!(matches!(r.action, Action::OpenUrl { ref url } if url.contains("/search?q=")));
        assert!(r.note.unwrap().contains("quota exceeded fixture"));
    }

    #[tokio::test]
    async fn unsupported_and_empty_requests_only_reply() {
        let r = Resolver::new(Platform::Desktop, &handoff_cfg())
            .resolve(
                Some("what time is it"),
                Intent::Unsupported {
                    transcript: "what time is it".into(),
                },
            )
            .await;
        assert!(matches!(r.action, Action::Reply { ref text } if text.contains("only play music")));
        let r = Resolver::new(Platform::Desktop, &handoff_cfg())
            .resolve(None, Intent::Play(PlayRequest::default()))
            .await;
        assert!(matches!(r.action, Action::Reply { .. }));
    }

    // The JSON below is a fixture written for these tests; it is not a
    // recorded answer of the live service.
    fn fixture_items() -> serde_json::Value {
        json!({"items":[
            {"id":{"kind":"youtube#video","videoId":"FIX0001"},"snippet":{"title":"Fixture One &amp; Friends"}},
            {"id":{"kind":"youtube#video","videoId":"FIX0002"},"snippet":{"title":"Fixture Two"}},
            {"id":{"kind":"youtube#video","videoId":"FIX0002"},"snippet":{"title":"Fixture Two again"}},
            {"id":{"kind":"youtube#channel","channelId":"CHAN"},"snippet":{"title":"not a video"}},
            {"id":{"kind":"youtube#video","videoId":"FIX0003"},"snippet":{"title":"Fixture Kids"}},
            {"id":{"kind":"youtube#video","videoId":"FIX0004"},"snippet":{"title":"Fixture Not Embeddable"}}
        ]})
    }

    // Status fixture: item 3 is designated made for kids, item 4 may not be
    // embedded. Both are dropped from the queue.
    fn fixture_status() -> serde_json::Value {
        json!({"items":[
            {"id":"FIX0001","status":{"embeddable":true,"madeForKids":false}},
            {"id":"FIX0002","status":{"embeddable":true,"madeForKids":false}},
            {"id":"FIX0003","status":{"embeddable":true,"madeForKids":true}},
            {"id":"FIX0004","status":{"embeddable":false,"madeForKids":false}}
        ]})
    }

    #[tokio::test]
    async fn embedded_play_makes_one_search_for_embeddable_videos_and_builds_a_queue() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/search"))
            .and(query_param("type", "video"))
            .and(query_param("videoEmbeddable", "true"))
            .and(query_param("videoSyndicated", "true"))
            .and(query_param("maxResults", "10"))
            .and(query_param("q", "Nirvana"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture_items()))
            .expect(1)
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/videos"))
            .and(query_param("part", "status"))
            .and(query_param("id", "FIX0001,FIX0002,FIX0003,FIX0004"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture_status()))
            .expect(1)
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("fixture-key", &s.uri());
        let r = Resolver::with_api(Platform::Desktop, Some(api))
            .resolve(Some("play Nirvana"), artist("Nirvana"))
            .await;
        match r.action {
            Action::PlayQueue {
                provider,
                query,
                items,
            } => {
                assert_eq!(provider, "youtube");
                assert_eq!(query, "Nirvana");
                let ids: Vec<_> = items.iter().map(|t| t.id.as_str()).collect();
                assert_eq!(ids, ["FIX0001", "FIX0002"]);
                assert_eq!(items[0].title, "Fixture One & Friends");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(r.source, Some(HandoffSource::YoutubeDataApi));
        assert_eq!(r.say, None);
    }

    #[tokio::test]
    async fn without_a_key_embedded_play_says_so_and_falls_back_to_the_hand_off() {
        let r = Resolver::with_api(Platform::Desktop, None)
            .resolve(None, artist("Nirvana"))
            .await;
        assert_eq!(
            r.action,
            Action::OpenUrl {
                url: "https://music.youtube.com/search?q=Nirvana".into()
            }
        );
        let say = r.say.unwrap();
        assert!(say.text.contains("No YouTube API key"), "{}", say.text);
        assert!(say.text.contains("Settings"));
        assert_eq!(say.tone, mrmanatee_core::Tone::Attention);
        assert_eq!(r.note.as_deref(), Some(say.text.as_str()));
    }

    #[tokio::test]
    async fn embedded_play_with_a_key_waits_for_the_terms_to_be_accepted() {
        let r = Resolver::with_api(
            Platform::Desktop,
            Some(YoutubeApi::with_base("fixture-key", "http://127.0.0.1:9")),
        )
        .terms_accepted(false)
        .resolve(None, artist("Nirvana"))
        .await;
        assert!(
            matches!(r.action, Action::Reply { ref text } if text.contains("accept the YouTube terms"))
        );
        assert!(r.say.is_some());
    }

    #[tokio::test]
    async fn a_fresh_configuration_reports_the_missing_key_and_hands_off() {
        let r = Resolver::new(Platform::Desktop, &MusicConfig::default())
            .resolve(Some("play Nirvana"), artist("Nirvana"))
            .await;
        assert_eq!(
            r.action,
            Action::OpenUrl {
                url: "https://music.youtube.com/search?q=Nirvana".into()
            }
        );
        assert_eq!(r.source, Some(HandoffSource::SearchPage));
        let say = r.say.unwrap();
        assert_eq!(say.text, NO_KEY);
        assert_eq!(say.tone, mrmanatee_core::Tone::Attention);
        assert_eq!(r.note.as_deref(), Some(NO_KEY));
    }

    #[tokio::test]
    async fn made_for_kids_and_not_embeddable_items_never_reach_the_queue() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture_items()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/videos"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture_status()))
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("k", &s.uri());
        let ids: Vec<String> = api
            .search_playable("x", 10)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(ids, ["FIX0001", "FIX0002"]);
    }

    #[tokio::test]
    async fn if_the_status_check_fails_nothing_is_embedded() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/search"))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture_items()))
            .mount(&s)
            .await;
        Mock::given(method("GET"))
            .and(path("/youtube/v3/videos"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(json!({"error":{"message":"status refused fixture"}})),
            )
            .mount(&s)
            .await;
        let r = Resolver::with_api(
            Platform::Desktop,
            Some(YoutubeApi::with_base("k", &s.uri())),
        )
        .resolve(None, artist("Nirvana"))
        .await;
        assert!(matches!(r.action, Action::OpenUrl { .. }));
        assert!(r.say.unwrap().text.contains("status refused fixture"));
    }

    #[tokio::test]
    async fn nothing_found_is_a_spoken_answer() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[]})))
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("k", &s.uri());
        let r = Resolver::with_api(Platform::Desktop, Some(api))
            .resolve(None, artist("Zzzzqqq"))
            .await;
        assert!(matches!(r.action, Action::Reply { ref text } if text.contains("could not find")));
        assert!(r.say.unwrap().text.contains("Zzzzqqq"));
    }

    #[tokio::test]
    async fn an_api_error_in_embedded_mode_falls_back_and_says_why() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(
                ResponseTemplate::new(403)
                    .set_body_json(json!({"error":{"message":"quota exceeded fixture"}})),
            )
            .mount(&s)
            .await;
        let api = YoutubeApi::with_base("k", &s.uri());
        let r = Resolver::with_api(Platform::Desktop, Some(api))
            .resolve(None, artist("Nirvana"))
            .await;
        assert!(matches!(r.action, Action::OpenUrl { .. }));
        assert!(r.say.unwrap().text.contains("quota exceeded fixture"));
    }

    #[tokio::test]
    async fn transport_intents_become_transport_actions() {
        use mrmanatee_core::Transport;
        let r = Resolver::with_api(Platform::Desktop, None)
            .resolve(Some("pause"), Intent::Control(Transport::Pause))
            .await;
        assert_eq!(
            r.action,
            Action::Transport {
                command: Transport::Pause
            }
        );
    }
}
