use mrmanatee_core::intent::MediaKind;
use mrmanatee_core::{Action, HandoffSource, Intent, Platform, PlayRequest, Resolution};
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

pub struct Resolver {
    platform: Platform,
    api: Option<YoutubeApi>,
}

impl Resolver {
    pub fn new(platform: Platform, youtube_key: Option<&str>) -> Resolver {
        Resolver {
            platform,
            api: youtube_key.map(YoutubeApi::new),
        }
    }

    pub fn with_api(platform: Platform, api: Option<YoutubeApi>) -> Resolver {
        Resolver { platform, api }
    }

    pub async fn resolve(&self, transcript: Option<&str>, intent: Intent) -> Resolution {
        let transcript = transcript.map(str::to_string);
        let (action, source, note) = match &intent {
            Intent::Play(req) if req.is_empty() => (
                Action::Reply {
                    text: WHAT_TO_PLAY.into(),
                },
                None,
                None,
            ),
            Intent::Play(req) => self.play(req).await,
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
            dry_run: false,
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

    fn artist(name: &str) -> Intent {
        Intent::Play(PlayRequest {
            artist: Some(name.into()),
            ..Default::default()
        })
    }

    #[tokio::test]
    async fn desktop_without_a_key_opens_a_search_page() {
        let r = Resolver::new(Platform::Desktop, None)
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
        let r = Resolver::new(Platform::Ios, None).resolve(None, i).await;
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
        let r = Resolver::new(Platform::Android, None)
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
            .resolve(None, artist("Nirvana"))
            .await;
        assert!(matches!(r.action, Action::OpenUrl { ref url } if url.contains("/search?q=")));
        assert!(r.note.unwrap().contains("quota exceeded fixture"));
    }

    #[tokio::test]
    async fn unsupported_and_empty_requests_only_reply() {
        let r = Resolver::new(Platform::Desktop, None)
            .resolve(
                Some("what time is it"),
                Intent::Unsupported {
                    transcript: "what time is it".into(),
                },
            )
            .await;
        assert!(matches!(r.action, Action::Reply { ref text } if text.contains("only play music")));
        let r = Resolver::new(Platform::Desktop, None)
            .resolve(None, Intent::Play(PlayRequest::default()))
            .await;
        assert!(matches!(r.action, Action::Reply { .. }));
    }
}
