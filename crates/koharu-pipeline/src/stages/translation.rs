use anyhow::Result;
use async_trait::async_trait;
use koharu_scene::{Authored, EntityId, FitsTo, LanguageTag, Origin, SourceText, Translation};
use koharu_translator::{TranslationRequest, Translator};

use crate::TranslationConfig;

use super::{StageInput, StageProcessor, finish, generation};

const PRODUCER: &str = "dev.koharu.pipeline.translation";

pub(super) struct Processor {
    config: TranslationConfig,
    translator: Translator,
}

impl Processor {
    pub(super) fn new(config: TranslationConfig, translator: Translator) -> Self {
        Self { config, translator }
    }

    pub(super) fn runs_locally(&self) -> bool {
        self.translator.runs_locally(&self.config.model)
    }
}

/// Whether a text layer belongs to the run. A detected layer has no geometry of its
/// own (it fits the region it was detected as), so a region run looks at that region.
fn layer_in_scope(input: &StageInput, layer: EntityId) -> Result<bool> {
    if input.contains_entity(layer)? {
        return Ok(true);
    }
    for relation in input.scene.relations_from_as::<FitsTo>(layer) {
        if input.contains_entity(relation.value().target)? {
            return Ok(true);
        }
    }
    Ok(false)
}

#[async_trait]
impl StageProcessor for Processor {
    fn model(&self) -> &'static str {
        Translator::model(&self.config.model)
    }

    fn unload(&self) -> bool {
        false
    }

    async fn load(&self) -> Result<()> {
        Ok(())
    }

    async fn process(&self, input: StageInput) -> Result<koharu_scene::Patch> {
        let mut targets = Vec::new();
        if let Some(group) = input.scene.page(input.page)?.text_group()? {
            for layer in group.text_layers()? {
                if !layer_in_scope(&input, layer.id())? {
                    continue;
                }
                let content = layer.content()?;
                let Some(source) = content.source()? else {
                    continue;
                };
                if !source.text.value.trim().is_empty() {
                    targets.push((content.id(), source.text.value));
                }
            }
        }
        let mut request = TranslationRequest::new(
            targets.iter().map(|(_, source)| source.clone()),
            koharu_translator::Language::English,
        );
        if let Some(instructions) = self.config.instructions.as_deref() {
            request = request.with_instructions(instructions);
        }
        if Translator::supports_vision(&self.config.model, &self.config.generation)
            && let Some(image) = input.images.get(&input.scene, input.page, "source").await?
        {
            request = request.with_image(image);
        }
        // The page's translation is the page's alone: a failure here is
        // logged and the run goes past it, the page's texts keeping their
        // source (upstream 3cf6b964 wraps the same failure in its Failed
        // error; the job's error naming lands with Tier-1 #11).
        let (provider, translated) = match self
            .translator
            .translate(&self.config.model, self.config.generation, request)
            .await
        {
            Ok(result) => result,
            Err(error) => {
                tracing::warn!(
                    page = %input.page,
                    error = %error,
                    "the page's translation failed; the run continues past it"
                );
                return finish(input.scene.edit());
            }
        };
        let language = LanguageTag::new(koharu_translator::Language::English.tag())?;
        let generated = generation(PRODUCER, provider)?;
        let mut edit = input.scene.edit_as(generated.clone());
        for (entity, _) in &targets {
            edit.observe::<SourceText>(*entity)?;
            edit.observe::<Translation>(*entity)?;
        }
        for ((entity, source), text) in targets.into_iter().zip(translated) {
            if input
                .scene
                .component::<Translation>(entity)?
                .is_some_and(|value| matches!(value.text.origin, Origin::User))
            {
                continue;
            }
            let text = if source.trim() == "\u{2026}" {
                "\u{2026}".to_owned()
            } else {
                text
            };
            edit.set(
                entity,
                &Translation {
                    text: Authored::generated(text, generated.clone()),
                    language: Some(language.clone()),
                },
            )?;
        }
        finish(edit)
    }
}
