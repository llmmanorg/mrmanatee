//! YouTube Data API v3 `search.list`, the official API, with the key the user
//! supplies. It is used only to find an item id; nothing returned is stored.

use mrmanatee_core::intent::MediaKind;
use mrmanatee_core::{Error, Result, Track};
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

    /// One `search.list` call for items that may be played in an embedded
    /// player: videos only, `videoEmbeddable=true`, `videoSyndicated=true`,
    /// music category. This is the only request made per spoken command.
    pub async fn search_playable(&self, text: &str, max: u8) -> Result<Vec<Track>> {
        let params = [
            ("part", "snippet".to_string()),
            ("q", text.to_string()),
            ("type", "video".to_string()),
            ("videoEmbeddable", "true".to_string()),
            ("videoSyndicated", "true".to_string()),
            ("videoCategoryId", "10".to_string()),
            ("maxResults", max.to_string()),
            ("safeSearch", "none".to_string()),
            ("key", self.key.clone()),
        ];
        let body = self.get_search(&params).await?;
        let found = Self::tracks_from(&body);
        self.only_playable(found).await
    }

    fn tracks_from(body: &Value) -> Vec<Track> {
        let mut out: Vec<Track> = Vec::new();
        for item in body["items"].as_array().into_iter().flatten() {
            let Some(id) = item["id"]["videoId"].as_str() else {
                continue;
            };
            if out.iter().any(|t| t.id == id) {
                continue;
            }
            let title = item["snippet"]["title"].as_str().unwrap_or("");
            out.push(Track {
                id: id.to_string(),
                title: decode_entities(title),
            });
        }
        out
    }

    /// The developer policies require a look up of the "made for kids" status
    /// of every video that is embedded, and no tracking for those. Such
    /// videos are left out of the queue. The same `videos.list` call
    /// (`part=status`, one quota unit, no search) confirms that each item may
    /// be embedded.
    async fn only_playable(&self, tracks: Vec<Track>) -> Result<Vec<Track>> {
        if tracks.is_empty() {
            return Ok(tracks);
        }
        let ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        let params = [
            ("part", "status".to_string()),
            ("id", ids.join(",")),
            ("key", self.key.clone()),
        ];
        let body = self.get("videos", &params).await?;
        let status: std::collections::HashMap<&str, (bool, bool)> = body["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some((
                    v["id"].as_str()?,
                    (
                        v["status"]["embeddable"].as_bool().unwrap_or(true),
                        v["status"]["madeForKids"].as_bool().unwrap_or(false),
                    ),
                ))
            })
            .collect();
        Ok(tracks
            .into_iter()
            .filter(|t| matches!(status.get(t.id.as_str()), Some((true, false))))
            .collect())
    }

    async fn get_search(&self, params: &[(&str, String)]) -> Result<Value> {
        self.get("search", params).await
    }

    async fn get(&self, method: &str, params: &[(&str, String)]) -> Result<Value> {
        let resp = self
            .http
            .get(format!("{}/youtube/v3/{method}", self.base))
            .query(params)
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
        Ok(body)
    }

    /// Best match for `text` (hand-off mode). Songs, artists and free text map to a music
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
        let body = self.get_search(&params).await?;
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

/// search.list returns titles with HTML entities.
fn decode_entities(t: &str) -> String {
    t.replace("&amp;", "&")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}
