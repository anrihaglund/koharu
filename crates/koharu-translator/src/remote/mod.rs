mod caiyun;
mod claude;
mod deepl;
mod deepseek;
mod gemini;
mod google_cloud;
mod grok;
mod lm_studio;
mod minimax;
mod openai;
mod openai_compatible;
mod openrouter;

use std::time::Duration;

use anyhow::Context;
use futures::{FutureExt, future::BoxFuture, future::join_all};
use reqwest::{Client, Method, RequestBuilder, StatusCode, header};
use serde::de::DeserializeOwned;

pub use caiyun::CaiyunConfig;
pub use claude::ClaudeConfig;
pub use deepl::DeepLConfig;
pub use deepseek::DeepSeekConfig;
pub use gemini::GeminiConfig;
pub use google_cloud::GoogleCloudConfig;
pub use grok::GrokConfig;
pub use lm_studio::LmStudioConfig;
pub use minimax::MiniMaxConfig;
pub use openai::OpenAiConfig;
pub use openai_compatible::OpenAiCompatibleConfig;
pub use openrouter::OpenRouterConfig;

use crate::{
    Error, GenerationConfig, Model, ModelSelection, Provider, ProvidersConfig, Result,
    TranslationRequest,
};

pub(crate) async fn translate(
    client: &Client,
    providers: &ProvidersConfig,
    selection: &ModelSelection,
    generation: &GenerationConfig,
    request: &TranslationRequest,
) -> Result<Vec<String>> {
    let model = || {
        selection
            .model
            .as_deref()
            .with_context(|| format!("{} requires a selected model", selection.provider))
    };
    match selection.provider {
        Provider::OpenAi => {
            openai::translate(client, &providers.openai, model()?, generation, request).await
        }
        Provider::Gemini => {
            gemini::translate(client, &providers.gemini, model()?, generation, request).await
        }
        Provider::Claude => {
            claude::translate(client, &providers.claude, model()?, generation, request).await
        }
        Provider::Grok => {
            grok::translate(client, &providers.grok, model()?, generation, request).await
        }
        Provider::MiniMax => {
            minimax::translate(client, &providers.minimax, model()?, generation, request).await
        }
        Provider::DeepSeek => {
            deepseek::translate(client, &providers.deepseek, model()?, generation, request).await
        }
        Provider::OpenAiCompatible => {
            openai_compatible::translate(
                client,
                &providers.openai_compatible,
                model()?,
                generation,
                request,
            )
            .await
        }
        Provider::OpenRouter => {
            openrouter::translate(client, &providers.openrouter, model()?, generation, request)
                .await
        }
        Provider::LmStudio => {
            lm_studio::translate(client, &providers.lm_studio, model()?, generation, request).await
        }
        Provider::DeepL => deepl::translate(client, &providers.deepl, request).await,
        Provider::GoogleCloudTranslation => {
            google_cloud::translate(client, &providers.google_cloud_translation, request).await
        }
        Provider::Caiyun => caiyun::translate(client, &providers.caiyun, request).await,
        Provider::Local => unreachable!("local translation has its own backend"),
    }
}

pub(crate) async fn models(client: &Client, providers: &ProvidersConfig) -> Vec<Model> {
    let mut models = Vec::new();
    let pending: Vec<BoxFuture<'_, Result<Vec<Model>>>> = vec![
        openai::models(client).boxed(),
        gemini::models(client).boxed(),
        claude::models(client).boxed(),
        grok::models(client).boxed(),
        minimax::models(client).boxed(),
        deepseek::models(client).boxed(),
        openai_compatible::models(client, &providers.openai_compatible).boxed(),
        openrouter::models(client).boxed(),
        lm_studio::models(client, &providers.lm_studio).boxed(),
        deepl::models().boxed(),
        google_cloud::models().boxed(),
        caiyun::models().boxed(),
    ];
    for result in join_all(pending).await {
        append_models(&mut models, result);
    }
    models.sort_by(|left, right| {
        left.provider
            .to_string()
            .cmp(&right.provider.to_string())
            .then_with(|| left.model.cmp(&right.model))
    });
    models.dedup_by(|left, right| left.provider == right.provider && left.model == right.model);
    models
}

fn append_models(models: &mut Vec<Model>, result: Result<Vec<Model>>) {
    match result {
        Ok(mut provider_models) => models.append(&mut provider_models),
        Err(error) => tracing::warn!(%error, "failed to list translation models"),
    }
}

pub(super) async fn send_json<T: DeserializeOwned>(
    provider: &'static str,
    request: RequestBuilder,
) -> Result<T> {
    // A model list is asked for fewer times than a reply: the interface waits
    // for it, while an overloaded provider takes minutes to recover.
    let attempts = match request
        .try_clone()
        .and_then(|probe| probe.build().ok())
        .is_some_and(|built| *built.method() == Method::GET)
    {
        true => LIST_ATTEMPTS,
        false => REPLY_ATTEMPTS,
    };
    send_with(provider, request, attempts).await
}

/// The longest wait a request is sent again after, as OpenAI's Python library
/// has it; a reply that asks for more fails with what it says.
const LONGEST_WAIT: Duration = Duration::from_secs(120);
/// A reply is asked for ten times, a second apart, then two, and so on to
/// thirty: an overloaded provider takes minutes to recover, and Gemini CLI
/// asks as often and waits as long (`DEFAULT_RETRY_OPTIONS`,
/// packages/core/src/utils/retry.ts at 60f8082b).
const REPLY_ATTEMPTS: u32 = 10;
/// A model list is asked for four times, as the interface waits for it.
const LIST_ATTEMPTS: u32 = 4;

/// One send's outcome.
enum Attempt<T> {
    /// The reply decoded.
    Done(T),
    /// The send failed for now: sent again after `asked`, or after the
    /// growing backoff when it names none.
    Again {
        error: Error,
        asked: Option<Duration>,
    },
    /// The send failed outright.
    Failed(Error),
}

async fn send_with<T: DeserializeOwned>(
    provider: &'static str,
    request: RequestBuilder,
    attempts: u32,
) -> Result<T> {
    for attempt in 1..=attempts {
        let Some(replayable) = request.try_clone() else {
            // The body can't be sent again; this send is the last chance.
            return match send_one::<T>(provider, request).await {
                Attempt::Done(value) => Ok(value),
                Attempt::Again { error, .. } | Attempt::Failed(error) => Err(error),
            };
        };
        match send_one::<T>(provider, replayable).await {
            Attempt::Done(value) => return Ok(value),
            Attempt::Failed(error) => return Err(error),
            Attempt::Again { error, asked } => {
                if attempt == attempts {
                    return Err(error);
                }
                let wait = match asked {
                    Some(asked) if asked > LONGEST_WAIT => {
                        tracing::warn!(
                            provider,
                            wait = ?asked,
                            "the reply asks to wait longer than the retry budget; giving up"
                        );
                        return Err(error);
                    }
                    Some(asked) => asked,
                    None => backoff(attempt),
                };
                tracing::warn!(provider, ?wait, attempt, "the reply failed for now; asking again");
                tokio::time::sleep(wait).await;
            }
        }
    }
    unreachable!("the loop returns on its last attempt")
}

/// A second, then two, then four, capped at thirty.
fn backoff(attempt: u32) -> Duration {
    Duration::from_secs((1u64 << attempt.saturating_sub(1)).min(30))
}

async fn send_one<T: DeserializeOwned>(
    provider: &'static str,
    request: RequestBuilder,
) -> Attempt<T> {
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            // A server that couldn't be reached, such as a local one that
            // isn't running, isn't tried again; a connection lost on the way
            // is.
            let connect = error.is_connect();
            let error =
                Error::Other(anyhow::Error::new(error).context(format!("{provider} request failed")));
            return if connect {
                Attempt::Failed(error)
            } else {
                Attempt::Again { error, asked: None }
            };
        }
    };
    // The headers go out before the body read consumes the response.
    let headers = response.headers().clone();
    let status = response.status();
    let text = match response.text().await {
        Ok(text) => text,
        Err(error) => {
            // The connection broke while the body was read.
            let error = Error::Other(
                anyhow::Error::new(error).context(format!("failed to read {provider} response")),
            );
            return Attempt::Again { error, asked: None };
        }
    };

    if !status.is_success() {
        let lower = text.to_ascii_lowercase();
        // A spent allowance is never sent again (OpenAI's `insufficient_quota`,
        // Google's `resource_exhausted`, DeepL's credit balance); a plain rate
        // limit is, after what its reply asks for.
        let spent = lower.contains("insufficient_quota")
            || lower.contains("resource_exhausted")
            || lower.contains("credit balance is too low");
        if spent {
            return Attempt::Failed(Error::QuotaExceeded { provider });
        }
        let error = Error::Api {
            provider,
            status: status.as_u16(),
            message: text.chars().take(4096).collect(),
        };
        let retryable = status == StatusCode::TOO_MANY_REQUESTS
            || status == StatusCode::REQUEST_TIMEOUT
            || status.is_server_error();
        return if retryable {
            let asked = retry_after(&headers).or_else(|| reset_wait(&headers));
            Attempt::Again { error, asked }
        } else {
            Attempt::Failed(error)
        };
    }

    match serde_json::from_str(&text) {
        Ok(value) => Attempt::Done(value),
        Err(error) => Attempt::Failed(
            Error::Other(
                anyhow::Error::new(error).context(format!("failed to decode {provider} response")),
            ),
        ),
    }
}

/// The wait a 429 reply asks for in `Retry-After`, when it names seconds.
fn retry_after(headers: &header::HeaderMap) -> Option<Duration> {
    let asked = headers.get(header::RETRY_AFTER)?.to_str().ok()?;
    Some(Duration::from_secs(asked.trim().parse().ok()?))
}

/// How long after now the spent allowances a reply's rate-limit headers name
/// reset. OpenRouter says so in place of a wait.
fn reset_wait(headers: &header::HeaderMap) -> Option<Duration> {
    [
        ("x-ratelimit-remaining-requests", "x-ratelimit-reset-requests"),
        ("x-ratelimit-remaining-tokens", "x-ratelimit-reset-tokens"),
    ]
    .into_iter()
    .filter_map(|(remaining, reset)| {
        let remaining: u64 = headers.get(remaining)?.to_str().ok()?.trim().parse().ok()?;
        (remaining == 0)
            .then_some(headers.get(reset)?)
            .and_then(|value| value.to_str().ok())
            .and_then(limit_duration)
    })
    .max()
}

/// Reads a rate-limit reset like `1s`, `6m`, or `1h30m`.
fn limit_duration(text: &str) -> Option<Duration> {
    let mut seconds = 0u64;
    let mut number = String::new();
    let mut named = false;
    for character in text.trim().chars() {
        match character {
            '0'..='9' => number.push(character),
            's' | 'm' | 'h' | 'd' => {
                let value: u64 = number.parse().ok()?;
                number.clear();
                seconds += match character {
                    's' => value,
                    'm' => value.saturating_mul(60),
                    'h' => value.saturating_mul(3_600),
                    _ => value.saturating_mul(86_400),
                };
                named = true;
            }
            _ => return None,
        }
    }
    (named && number.is_empty()).then(|| Duration::from_secs(seconds))
}
