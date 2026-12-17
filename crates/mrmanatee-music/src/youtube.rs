//! YouTube Data API v3 `search.list`, the official API, with the key the user
//! supplies. It is used only to find an item id; nothing returned is stored.

use mrmanatee_core::intent::MediaKind;
use mrmanatee_core::{Error, Result};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YoutubeHit {
    Video(String),
    Playlist(String),
}

#[derive(Clone)]
pub struct YoutubeApi {
    http: reqwest::Client,
    key: String,
    base: String,
}

impl YoutubeApi {
    pub fn new(key: &str) -> YoutubeApi {
        YoutubeApi::with_base(key, "https://youtube.googleapis.com")
    }

    /// For tests that serve fixtures.
    pub fn with_base(key: &str, base: &str) -> YoutubeApi {
        YoutubeApi {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(15))
                .build()
                .expect("http client"),
            key: key.to_string(),
            base: base.trim_end_matches('/').to_string(),
        }
    }

    /// Best match for `text`. Songs, artists and free text map to a music
    /// video (category 10); albums and playlists to a playlist.
    pub async fn find(&self, kind: MediaKind, text: &str) -> Result<Option<YoutubeHit>> {
        let want_playlist = matches!(kind, MediaKind::Album | MediaKind::Playlist);
        let mut params = vec![
            ("part", "snippet".to_string()),
            ("q", text.to_string()),
            ("maxResults", "1".to_string()),
            ("safeSearch", "none".to_string()),
            ("key", self.key.clone()),
        ];
        if want_playlist {
            params.push(("type", "playlist".into()));
        } else {
            params.push(("type", "video".into()));
            params.push(("videoCategoryId", "10".into()));
        }
        let resp = self
            .http
            .get(format!("{}/youtube/v3/search", self.base))
            .query(&params)
            .send()
            .await
            .map_err(|e| Error::YoutubeApi(e.without_url().to_string()))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| Error::YoutubeApi(format!("unreadable answer: {}", e.without_url())))?;
        if !status.is_success() {
            let reason = body["error"]["message"]
                .as_str()
                .unwrap_or("request refused");
            return Err(Error::YoutubeApi(format!(
                "{} ({})",
                reason,
                status.as_u16()
            )));
        }
        let id = &body["items"][0]["id"];
        if let Some(v) = id["videoId"].as_str() {
            Ok(Some(YoutubeHit::Video(v.to_string())))
        } else if let Some(p) = id["playlistId"].as_str() {
            Ok(Some(YoutubeHit::Playlist(p.to_string())))
        } else {
            Ok(None)
        }
    }
}
