//! Translation through an OpenAI-compatible server.

mod backend;
mod error;
mod language;
mod model;
mod prompt;
mod provider;
mod remote;

use std::time::Duration;

use error::{Error, Misfit, Result};

pub use backend::{TranslationContext, TranslationRequest};
pub use language::Language;
pub use model::{GenerationConfig, Model, ModelSelection};
pub(crate) use model::display_name;
pub use provider::{Provider, ProviderConfig, ProvidersConfig};

#[derive(Clone)]
pub struct Translator {
    providers: koharu_config::Config<ProvidersConfig>,
    client: reqwest::Client,
}

impl Translator {
    pub fn from_config(providers: koharu_config::Config<ProvidersConfig>) -> anyhow::Result<Self> {
        Ok(Self {
            providers,
            client: koharu_runtime::http_client()?,
        })
    }

    #[must_use]
    pub fn model(selection: &ModelSelection) -> &'static str {
        selection.provider.into()
    }

    #[must_use]
    pub fn supports_vision(_selection: &ModelSelection, generation: &GenerationConfig) -> bool {
        generation.vision.unwrap_or(false)
    }

    #[tracing::instrument(
        target = "koharu_metrics",
        name = "model_run",
        skip_all,
        fields(
            stage = "translation",
            provider = %selection.provider,
            model = selection.model.as_deref().unwrap_or("provider_default"),
            target_language = request.target_language.tag(),
            outcome = tracing::field::Empty,
        ),
    )]
    pub async fn translate(
        &self,
        selection: &ModelSelection,
        generation: GenerationConfig,
        mut request: TranslationRequest,
    ) -> anyhow::Result<(&'static str, Vec<String>)> {
        let _metric = tracing::info_span!(
            target: "koharu_metrics",
            "translation_request",
            provider = %selection.provider,
            model = selection.model.as_deref().unwrap_or("provider_default"),
            target_language = request.target_language.tag(),
        );
        let provider = selection.provider;
        let provider_id: &'static str = provider.into();
        if request.segments.is_empty() {
            tracing::Span::current().record("outcome", "skipped");
            return Ok((provider_id, request.segments));
        }

        let generation = generation.for_model(selection);

        if Self::supports_vision(selection, &generation) {
            request.prepare_image()?;
        } else {
            request.remove_image();
        }

        let expected = request.segments.len();
        // A reply that holds no answer the page can take is asked for once
        // more, and fails the page alone if that one doesn't either (upstream
        // d06891e6/3cf6b964).
        let translated = match self.translate_once(selection, &generation, &request).await {
            Ok(translated) => translated,
            Err(error) if error.root_cause().is::<Misfit>() => {
                tracing::warn!(
                    provider = provider_id,
                    "the answer didn't fit its page; asking once more"
                );
                self.translate_once(selection, &generation, &request)
                    .await?
            }
            Err(error) => return Err(error),
        };
        if translated.len() != expected {
            return Err(Error::SegmentCount {
                provider: provider_id,
                expected,
                actual: translated.len(),
            }
            .into());
        }
        tracing::Span::current().record("outcome", "completed");
        Ok((provider_id, translated))
    }

    /// One request for the page's translations, whatever the provider.
    async fn translate_once(
        &self,
        selection: &ModelSelection,
        generation: &GenerationConfig,
        request: &TranslationRequest,
    ) -> anyhow::Result<Vec<String>> {
        let providers = self.providers.read()?.clone();
        Ok(remote::translate(&self.client, &providers, selection, generation, request).await?)
    }

    #[tracing::instrument(skip_all)]
    pub async fn models() -> anyhow::Result<Vec<Model>> {
        static CLIENT: tokio::sync::OnceCell<reqwest::Client> = tokio::sync::OnceCell::const_new();

        let providers = ProvidersConfig::load()?;
        let providers = providers.read()?.clone();
        let client = CLIENT
            .get_or_try_init(|| async {
                reqwest::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
            })
            .await?;
        Ok(remote::models(client, &providers).await)
    }
}
