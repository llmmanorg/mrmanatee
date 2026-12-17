use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("cannot reach llmman at {url}: {reason}")]
    LlmmanUnreachable { url: String, reason: String },
    #[error("llmman answered {status} for {what}: {body}")]
    LlmmanStatus {
        what: &'static str,
        status: u16,
        body: String,
    },
    #[error("llmman returned something unexpected for {what}: {reason}")]
    LlmmanProtocol { what: &'static str, reason: String },
    #[error("the wake phrase {0:?} is not usable: {1}")]
    BadWakePhrase(String, &'static str),
    #[error("configuration error: {0}")]
    Config(String),
    #[error("audio error: {0}")]
    Audio(String),
    #[error("could not hand off to YouTube Music: {0}")]
    Handoff(String),
    #[error("YouTube Data API: {0}")]
    YoutubeApi(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// A short sentence that is safe to show to the user as is.
    pub fn user_message(&self) -> String {
        self.to_string()
    }
}
