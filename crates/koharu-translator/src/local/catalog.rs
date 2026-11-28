use std::path::PathBuf;

use koharu_runtime::HuggingFaceFile;

use crate::{ModelGeneration, ModelSelection, QuantizationDefinition};

/// Dormant while the GGUF catalog is empty (hosted-only translation); the
/// machinery stays for future catalog entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum SupportedLanguages {
    All,
    Limited(&'static [crate::Language]),
}

impl SupportedLanguages {
    #[must_use]
    pub(crate) fn contains(self, language: crate::Language) -> bool {
        match self {
            Self::All => true,
            Self::Limited(languages) => languages.contains(&language),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LocalModelDescriptor {
    pub(crate) id: &'static str,
    pub(crate) reasoning: bool,
    pub(crate) name: &'static str,
    pub(crate) quantizations: &'static [QuantizationDefinition],
    pub(crate) generation: ModelGeneration,
    pub(crate) repository: &'static str,
    pub(crate) revision: &'static str,
    pub(crate) projector: Option<&'static str>,
    pub(crate) target_languages: SupportedLanguages,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize, specta::Type)]
#[serde(default)]
pub struct LocalConfig {}

// The GGUF catalog is intentionally empty: translation runs through
// localhost servers (LM Studio, OpenAI-compatible) and hosted API providers.
// Reintroduce a descriptor here to offer an embedded model again.
pub(super) static MODELS: &[LocalModelDescriptor] = &[];

pub(crate) struct ResolvedLocalModel {
    pub(crate) model: PathBuf,
    pub(crate) projector: Option<PathBuf>,
}

impl LocalModelDescriptor {
    pub(crate) fn file(self, filename: &'static str) -> HuggingFaceFile<'static> {
        HuggingFaceFile::pinned(self.repository, self.revision, filename)
    }

    pub(crate) async fn resolve(
        self,
        selection: &ModelSelection,
    ) -> anyhow::Result<ResolvedLocalModel> {
        let filename = self.filename(selection.quantization.as_deref())?;
        let model = self.file(filename).resolve();
        let projector = async {
            match self.projector {
                Some(filename) => Ok(Some(self.file(filename).resolve().await?)),
                None => Ok(None),
            }
        };
        let (model, projector) = tokio::try_join!(model, projector)?;
        Ok(ResolvedLocalModel { model, projector })
    }

    fn filename(self, quantization: Option<&str>) -> anyhow::Result<&'static str> {
        let quantization = quantization.or_else(|| {
            self.quantizations
                .first()
                .map(|quantization| quantization.id)
        });
        let quantization = quantization
            .ok_or_else(|| anyhow::anyhow!("local model '{}' has no quantizations", self.id))?;
        let definition = self
            .quantizations
            .iter()
            .find(|definition| definition.id == quantization)
            .ok_or_else(|| {
                anyhow::anyhow!("unknown quantization '{quantization}' for '{}'", self.id)
            })?;
        Ok(definition.filename)
    }
}
