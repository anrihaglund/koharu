use std::path::PathBuf;

use anyhow::Context;

use crate::{Store, download};

const HUB: &str = "https://huggingface.co";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum RepositoryKind {
    Model,
    Dataset,
}

/// An immutable file snapshot hosted by Hugging Face.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct HuggingFaceFile<'a> {
    kind: RepositoryKind,
    repository: &'a str,
    revision: &'a str,
    filename: &'a str,
}

impl<'a> HuggingFaceFile<'a> {
    #[must_use]
    pub const fn pinned(repository: &'a str, revision: &'a str, filename: &'a str) -> Self {
        Self {
            kind: RepositoryKind::Model,
            repository,
            revision,
            filename,
        }
    }

    #[must_use]
    pub const fn pinned_dataset(repository: &'a str, revision: &'a str, filename: &'a str) -> Self {
        Self {
            kind: RepositoryKind::Dataset,
            ..Self::pinned(repository, revision, filename)
        }
    }

    #[must_use]
    pub fn exists(self) -> bool {
        self.path().is_file()
    }

    /// Downloads the file over plain ranged HTTP, which counts bytes as they
    /// arrive. The Hub's Xet client hands them over in order, tens of
    /// megabytes at a time, so its progress stands still and then jumps.
    #[tracing::instrument(skip_all)]
    pub async fn resolve(self) -> anyhow::Result<PathBuf> {
        Store::file(self.path(), move |stage| async move {
            download::fetch_as(self.filename, self.url()?.as_str(), &stage).await
        })
        .await
    }

    fn url(self) -> anyhow::Result<reqwest::Url> {
        let mut url = reqwest::Url::parse(HUB)?;
        let mut segments = url
            .path_segments_mut()
            .ok()
            .context("the Hub's address takes no path")?;
        if self.kind == RepositoryKind::Dataset {
            segments.push("datasets");
        }
        segments
            .extend(self.repository.split('/'))
            .push("resolve")
            .push(self.revision)
            .extend(self.filename.split('/'));
        drop(segments);
        Ok(url)
    }

    fn path(self) -> PathBuf {
        Store::root()
            .join("hugging-face")
            .join(match self.kind {
                RepositoryKind::Model => "models",
                RepositoryKind::Dataset => "datasets",
            })
            .join(self.repository.replace(['/', '\\'], "--"))
            .join("snapshots")
            .join(self.revision)
            .join(self.filename)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_asked_for_at_its_resolve_address() {
        let model = HuggingFaceFile::pinned("owner/name", "abc", "weights.safetensors");
        assert_eq!(
            model.url().unwrap().as_str(),
            "https://huggingface.co/owner/name/resolve/abc/weights.safetensors"
        );
        let dataset = HuggingFaceFile::pinned_dataset("owner/name", "abc", "fonts/A B#1.ttf");
        assert_eq!(
            dataset.url().unwrap().as_str(),
            "https://huggingface.co/datasets/owner/name/resolve/abc/fonts/A%20B%231.ttf"
        );
    }
}
