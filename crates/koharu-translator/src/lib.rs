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
pub(crate) use model::display_name;
pub use model::{GenerationConfig, Model, ModelSelection};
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

    /// Whether the selected model is served from this machine, where it shares the GPU. A
    /// server addressed by this machine's name or network address counts as elsewhere.
    #[must_use]
    pub fn runs_locally(&self, selection: &ModelSelection) -> bool {
        match selection.provider {
            Provider::OpenAiCompatible => self.providers.read().map_or(true, |providers| {
                providers
                    .openai_compatible
                    .base_url
                    .as_ref()
                    .is_none_or(is_loopback)
            }),
        }
    }

    pub async fn translate(
        &self,
        selection: &ModelSelection,
        generation: GenerationConfig,
        mut request: TranslationRequest,
    ) -> anyhow::Result<(&'static str, Vec<String>)> {
        let provider = selection.provider;
        let provider_id: &'static str = provider.into();
        if request.segments.is_empty() {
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
        let mut translated = match self.translate_once(selection, &generation, &request).await {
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
        if has_blank(&request.segments, &translated) {
            tracing::warn!(
                provider = provider_id,
                "the answer left a text blank; asking once more"
            );
            let again = self
                .translate_once(selection, &generation, &request)
                .await
                .inspect_err(|error| tracing::warn!(%error, "asking again failed"))
                .ok();
            fill_blanks(&mut translated, again.as_deref(), &request.segments);
        }
        if translated.len() != expected {
            return Err(Error::SegmentCount {
                provider: provider_id,
                expected,
                actual: translated.len(),
            }
            .into());
        }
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
fn blank(source: &str, translation: &str) -> bool {
    translation.trim().is_empty() && !source.trim().is_empty()
}

fn has_blank(sources: &[String], translations: &[String]) -> bool {
    sources
        .iter()
        .zip(translations)
        .any(|(source, translation)| blank(source, translation))
}

/// Takes each blank translation from the second answer, or keeps the source
/// where that is blank too (upstream efbb1842 asks again the same way).
fn fill_blanks(translations: &mut [String], again: Option<&[String]>, sources: &[String]) {
    for (index, (translation, source)) in translations.iter_mut().zip(sources).enumerate() {
        if blank(source, translation) {
            *translation = again
                .and_then(|again| again.get(index))
                .filter(|again| !blank(source, again))
                .unwrap_or(source)
                .clone();
        }
    }
}

fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(address)) => address.is_loopback() || address.is_unspecified(),
        Some(url::Host::Ipv6(address)) => address.is_loopback() || address.is_unspecified(),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_loopback_server_counts_as_local() {
        let local = |url: &str| super::is_loopback(&url::Url::parse(url).unwrap());
        for url in [
            "http://127.0.0.1:1337/v1",
            "http://localhost:1234/v1",
            "http://LocalHost./v1",
            "http://[::1]:8080/v1",
            "http://0.0.0.0:8080/v1",
        ] {
            assert!(local(url), "{url}");
        }
        for url in [
            "https://api.openai.com/v1",
            "http://192.168.1.20:1234/v1",
            "http://localhost.example.com/v1",
        ] {
            assert!(!local(url), "{url}");
        }
    }

    #[test]
    fn blank_translations_come_from_the_second_answer_or_keep_the_source() {
        let sources = ["a", "b", "c"].map(str::to_owned);
        let mut translated = ["A", " ", ""].map(str::to_owned);
        assert!(super::has_blank(&sources, &translated));
        let again = ["x", "B", " "].map(str::to_owned);
        super::fill_blanks(&mut translated, Some(&again), &sources);
        assert_eq!(translated, ["A", "B", "c"]);
    }
}
