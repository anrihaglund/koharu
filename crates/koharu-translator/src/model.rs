use serde::{Deserialize, Serialize};
use specta::Type;

use crate::Provider;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct GenerationConfig {
    pub temperature: Option<f32>,
    pub top_k: Option<u32>,
    pub top_p: Option<f32>,
    pub min_p: Option<f32>,
    pub max_tokens: Option<u32>,
    pub repeat_penalty: Option<f32>,
    pub frequency_penalty: Option<f32>,
    pub presence_penalty: Option<f32>,
    pub reasoning: Option<bool>,
    pub vision: Option<bool>,
}

impl Default for GenerationConfig {
    fn default() -> Self {
        Self {
            temperature: None,
            top_k: None,
            top_p: None,
            min_p: None,
            max_tokens: None,
            repeat_penalty: None,
            frequency_penalty: None,
            presence_penalty: None,
            reasoning: Some(false),
            vision: Some(false),
        }
    }
}

impl GenerationConfig {
    pub(crate) fn for_model(self, model: &ModelSelection) -> Self {
        Self {
            reasoning: if model.reasoning {
                self.reasoning
            } else {
                None
            },
            vision: if model.vision { self.vision } else { None },
            ..self
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, Type)]
pub struct ModelSelection {
    pub provider: Provider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub vision: bool,
    #[serde(default)]
    pub reasoning: bool,
}

impl Default for ModelSelection {
    /// The default points at the OpenAI-compatible localhost server; a model
    /// must be picked there.
    fn default() -> Self {
        Self {
            provider: Provider::OpenAiCompatible,
            model: None,
            vision: false,
            reasoning: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Type)]
pub struct Model {
    pub provider: Provider,
    pub model: Option<String>,
    pub name: String,
    pub vision: bool,
    pub reasoning: bool,
}

#[must_use]
pub(crate) fn display_name(model: &str) -> String {
    model
        .rsplit_once('/')
        .map_or(model, |(_, model)| model)
        .split(['-', '_'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut characters = part.chars();
            characters.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(characters).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(vision: bool, reasoning: bool) -> ModelSelection {
        ModelSelection {
            provider: Provider::OpenAiCompatible,
            model: Some("publisher/model".to_owned()),
            vision,
            reasoning,
        }
    }

    #[test]
    fn generation_omits_unsupported_model_capabilities() {
        let generation = GenerationConfig {
            vision: Some(true),
            reasoning: Some(false),
            ..GenerationConfig::default()
        };
        let supported = generation.for_model(&selection(true, true));
        assert_eq!(supported.vision, Some(true));
        assert_eq!(supported.reasoning, Some(false));

        let unsupported = generation.for_model(&selection(false, false));
        assert_eq!(unsupported.vision, None);
        assert_eq!(unsupported.reasoning, None);
    }

    #[test]
    fn removed_providers_fall_back_to_openai_compatible() {
        let selection: ModelSelection = serde_json::from_value(serde_json::json!({
            "provider": "deepl",
            "model": null
        }))
        .unwrap();
        assert_eq!(selection.provider, Provider::OpenAiCompatible);
    }

    #[test]
    fn model_selection_defaults_missing_capabilities() {
        let selection: ModelSelection = serde_json::from_value(serde_json::json!({
            "provider": "openai-compatible",
            "model": "publisher/model"
        }))
        .unwrap();
        assert!(!selection.vision);
        assert!(!selection.reasoning);
    }
}
