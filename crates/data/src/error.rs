use fondkoll_core::CoreError;
use thiserror::Error;

/// Errors from data sources and storage.
#[derive(Debug, Error)]
pub enum DataError {
    #[error("HTTP request failed: {0}")]
    /// Built through `From`, which redacts credentials in the URL.
    Http(#[source] reqwest::Error),

    #[error("{url} returned HTTP {status}")]
    Status { url: String, status: u16 },

    #[error("not found: {0}")]
    NotFound(String),

    #[error("rate limited by {0}")]
    RateLimited(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("XML error: {0}")]
    Xml(String),

    #[error("could not parse {what}: {detail}")]
    Parse { what: String, detail: String },

    #[error(transparent)]
    Core(#[from] CoreError),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("background task failed: {0}")]
    Task(String),
}

impl From<reqwest::Error> for DataError {
    /// reqwest errors print their URL; keep API keys in it out of errors.
    fn from(mut e: reqwest::Error) -> Self {
        if let Some(url) = e.url_mut() {
            crate::http::redact_url(url);
        }
        DataError::Http(e)
    }
}

impl DataError {
    pub fn parse(what: impl Into<String>, detail: impl ToString) -> Self {
        DataError::Parse {
            what: what.into(),
            detail: detail.to_string(),
        }
    }
}

impl From<quick_xml::Error> for DataError {
    fn from(e: quick_xml::Error) -> Self {
        DataError::Xml(e.to_string())
    }
}

impl From<tokio::task::JoinError> for DataError {
    fn from(e: tokio::task::JoinError) -> Self {
        DataError::Task(e.to_string())
    }
}

pub type Result<T, E = DataError> = std::result::Result<T, E>;
