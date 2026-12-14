use std::{error::Error as StdError, fmt};

use crate::Stage;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorKind {
    InvalidInput,
    ModelLoad,
    Processing,
    Commit,
    InvalidOutput,
}

#[derive(Debug)]
pub struct PipelineError {
    pub stage: Option<Stage>,
    pub kind: ErrorKind,
    /// The page the failure belongs to, named for the job's activity
    /// (upstream 0.84.0 names the page its run failed on).
    pub page: Option<String>,
    source: anyhow::Error,
}

impl PipelineError {
    pub(crate) fn new(
        kind: ErrorKind,
        stage: Option<Stage>,
        source: impl Into<anyhow::Error>,
    ) -> Self {
        Self {
            stage,
            kind,
            page: None,
            source: source.into(),
        }
    }

    /// Names the page, when the failure doesn't carry one yet.
    pub(crate) fn with_page(mut self, page: Option<String>) -> Self {
        if self.page.is_none() {
            self.page = page;
        }
        self
    }
}

impl fmt::Display for PipelineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let page = self.page.as_deref();
        match (self.stage, page) {
            (Some(stage), Some(page)) if formatter.alternate() => {
                write!(
                    formatter,
                    "pipeline {stage} failed on page {page}: {:#}",
                    self.source
                )
            }
            (Some(stage), Some(page)) => {
                write!(
                    formatter,
                    "pipeline {stage} failed on page {page}: {}",
                    self.source
                )
            }
            (Some(stage), None) if formatter.alternate() => {
                write!(formatter, "pipeline {stage} failed: {:#}", self.source)
            }
            (Some(stage), None) => write!(formatter, "pipeline {stage} failed: {}", self.source),
            (None, Some(page)) if formatter.alternate() => {
                write!(
                    formatter,
                    "pipeline failed on page {page}: {:#}",
                    self.source
                )
            }
            (None, Some(page)) => {
                write!(formatter, "pipeline failed on page {page}: {}", self.source)
            }
            (None, None) if formatter.alternate() => {
                write!(formatter, "pipeline failed: {:#}", self.source)
            }
            (None, None) => write!(formatter, "pipeline failed: {}", self.source),
        }
    }
}

impl StdError for PipelineError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(self.source.as_ref())
    }
}
