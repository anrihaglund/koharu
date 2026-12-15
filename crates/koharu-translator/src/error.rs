use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{provider} returned {actual} segments; expected {expected}")]
    SegmentCount {
        provider: &'static str,
        expected: usize,
        actual: usize,
    },
    #[error("{provider} quota or rate limit was exceeded")]
    QuotaExceeded { provider: &'static str },
    #[error("{provider} API request failed with HTTP {status}: {message}")]
    Api {
        provider: &'static str,
        status: u16,
        message: String,
    },
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

/// The reply holds no answer this page can take, so the page is asked for once
/// more before its failure counts (upstream d06891e6: ask once more for one
/// that doesn't fit its page).
#[derive(Debug, thiserror::Error)]
#[error("the answer doesn't fit the page's segments")]
pub(crate) struct Misfit;
