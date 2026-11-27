use anyhow::{Result, bail};
use koharu_translator::{GenerationConfig, Language};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use specta::Type;

use crate::stages::KoharuLayoutHighresConfig;

#[derive(Clone, Debug, PartialEq, Type)]
pub struct PipelineConfig {
    pub detection: DetectionModel,
    pub ocr: OcrModel,
    pub translation: TranslationConfig,
    pub inpainting: InpaintingModel,
    /// Settings for every model are kept independently of the active model.
    /// The active stage fields above only select which profile is used.
    pub processor: ProcessorConfig,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
struct PipelineFile {
    detection: ModelSelection,
    ocr: ModelSelection,
    translation: TranslationConfig,
    inpainting: ModelSelection,
    #[serde(default)]
    processor: ProcessorConfig,
}

impl Default for PipelineFile {
    fn default() -> Self {
        Self {
            detection: ModelSelection {
                model: "koharu-layout-highres".to_owned(),
            },
            ocr: ModelSelection {
                model: "hayai-ocr".to_owned(),
            },
            translation: TranslationConfig::default(),
            inpainting: ModelSelection {
                model: "lama".to_owned(),
            },
            processor: ProcessorConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
struct ModelSelection {
    model: String,
}

impl Serialize for PipelineConfig {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let detection = match &self.detection {
            DetectionModel::KoharuLayoutHighres(_) => "koharu-layout-highres",
        };
        let ocr = match &self.ocr {
            OcrModel::HayaiOcr => "hayai-ocr",
        };
        let inpainting = match &self.inpainting {
            InpaintingModel::LaMa {} => "lama",
        };
        let mut processor = self.processor.clone();
        let DetectionModel::KoharuLayoutHighres(config) = &self.detection;
        processor
            .koharu_layout_highres
            .get_or_insert_with(|| config.clone());
        PipelineFile {
            detection: ModelSelection {
                model: detection.to_owned(),
            },
            ocr: ModelSelection {
                model: ocr.to_owned(),
            },
            translation: self.translation.clone(),
            inpainting: ModelSelection {
                model: inpainting.to_owned(),
            },
            processor,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PipelineConfig {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let file = PipelineFile::deserialize(deserializer)?;
        let detection = match file.detection.model.as_str() {
            "koharu-layout-highres" => DetectionModel::KoharuLayoutHighres(
                file.processor
                    .koharu_layout_highres
                    .clone()
                    .unwrap_or_default(),
            ),
            // A saved configuration may name a model this build no longer
            // ships; refusing to start over one leaves the application
            // unusable until the file is edited by hand.
            model => {
                tracing::warn!(
                    model = %model,
                    "unsupported detection model; using the default"
                );
                DetectionModel::KoharuLayoutHighres(KoharuLayoutHighresConfig::default())
            }
        };
        let ocr = match file.ocr.model.as_str() {
            "hayai-ocr" => OcrModel::HayaiOcr,
            model => {
                tracing::warn!(model = %model, "unsupported OCR model; using the default");
                OcrModel::HayaiOcr
            }
        };
        let inpainting = match file.inpainting.model.as_str() {
            "lama" => InpaintingModel::LaMa {},
            model => {
                tracing::warn!(
                    model = %model,
                    "unsupported inpainting model; using the default"
                );
                InpaintingModel::LaMa {}
            }
        };
        Ok(Self {
            detection,
            ocr,
            translation: file.translation,
            inpainting,
            processor: file.processor,
        })
    }
}

impl Default for PipelineConfig {
    fn default() -> Self {
        Self {
            detection: DetectionModel::KoharuLayoutHighres(KoharuLayoutHighresConfig::default()),
            ocr: OcrModel::HayaiOcr,
            translation: TranslationConfig::default(),
            inpainting: InpaintingModel::LaMa {},
            processor: ProcessorConfig::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
pub struct TranslationConfig {
    pub model: koharu_translator::ModelSelection,
    pub generation: GenerationConfig,
    #[specta(type = String)]
    pub target_language: Language,
    pub instructions: Option<String>,
}

impl Default for TranslationConfig {
    fn default() -> Self {
        Self {
            model: koharu_translator::ModelSelection::default(),
            generation: GenerationConfig::default(),
            target_language: Language::English,
            instructions: None,
        }
    }
}

impl PipelineConfig {
    pub fn load() -> anyhow::Result<koharu_config::Config<Self>> {
        koharu_config::load("pipeline")
    }

    pub fn detection(&self) -> Result<DetectionModel> {
        let DetectionModel::KoharuLayoutHighres(config) = &self.detection;
        Ok(DetectionModel::KoharuLayoutHighres(
            self.processor
                .koharu_layout_highres
                .clone()
                .unwrap_or_else(|| config.clone()),
        ))
    }

    pub fn inpainting(&self) -> Result<InpaintingModel> {
        Ok(self.inpainting.clone())
    }

    pub fn validate(&self) -> Result<()> {
        let _ = self.detection()?;
        let _ = self.inpainting()?;
        if !matches!(self.ocr, OcrModel::HayaiOcr) {
            bail!("unsupported OCR model")
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, Type)]
#[serde(default)]
pub struct ProcessorConfig {
    #[serde(rename = "koharu-layout-highres")]
    pub koharu_layout_highres: Option<KoharuLayoutHighresConfig>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "model")]
pub enum DetectionModel {
    #[serde(rename = "koharu-layout-highres")]
    KoharuLayoutHighres(KoharuLayoutHighresConfig),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "model")]
pub enum OcrModel {
    #[serde(rename = "hayai-ocr")]
    HayaiOcr,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Type)]
#[serde(tag = "model")]
pub enum InpaintingModel {
    #[serde(rename = "lama")]
    LaMa {},
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_select_one_processor_for_each_phase() {
        let config = PipelineConfig::default();

        assert!(matches!(
            config.detection,
            DetectionModel::KoharuLayoutHighres(_)
        ));
        assert!(matches!(config.ocr, OcrModel::HayaiOcr));
        assert!(matches!(config.inpainting, InpaintingModel::LaMa {}));
    }

    #[test]
    fn parses_phase_keyed_processor_configuration() {
        let config: PipelineConfig = toml::from_str(
            r#"
                [detection]
                model = "koharu-layout-highres"

                [ocr]
                model = "hayai-ocr"

                [inpainting]
                model = "lama"

                [processor."koharu-layout-highres"]
                text_threshold = 0.25
            "#,
        )
        .unwrap();

        assert!(matches!(
            config.detection(),
            Ok(DetectionModel::KoharuLayoutHighres(config))
                if config.text_threshold == Some(0.25)
        ));
        assert!(matches!(config.ocr, OcrModel::HayaiOcr));
        assert!(matches!(
            config.inpainting(),
            Ok(InpaintingModel::LaMa {})
        ));
    }

    #[test]
    fn missing_slots_use_defaults() {
        let config = toml::from_str::<PipelineConfig>("").unwrap();

        assert_eq!(config, PipelineConfig::default());
    }

    #[test]
    fn removed_models_fall_back_to_defaults() {
        let config = toml::from_str::<PipelineConfig>(
            r#"
                [detection]
                model = "koharu-layout-rfdetr-seg-2xl"
                legacy_threshold = 0.5

                [ocr]
                model = "manga-ocr"
                legacy_language = "ja"

                [inpainting]
                model = "flux2-klein"
                legacy_resolution = 1024
            "#,
        )
        .unwrap();

        // Models this build no longer ships fall back to the defaults
        // instead of refusing to start.
        assert!(matches!(
            config.detection,
            DetectionModel::KoharuLayoutHighres(_)
        ));
        assert!(matches!(config.ocr, OcrModel::HayaiOcr));
        assert!(matches!(config.inpainting(), Ok(InpaintingModel::LaMa {})));
    }

    #[test]
    fn parses_detection_options() {
        let config = toml::from_str::<PipelineConfig>(
            r#"
                [detection]
                model = "koharu-layout-highres"

                [processor."koharu-layout-highres"]
                text_threshold = 0.25
                onomatopoeia_threshold = 0.35
                bubble_threshold = 0.45
                panel_threshold = 0.55
            "#,
        )
        .unwrap();

        assert!(matches!(
            config.detection().unwrap(),
            DetectionModel::KoharuLayoutHighres(config)
                if config.text_threshold == Some(0.25)
                    && config.onomatopoeia_threshold == Some(0.35)
                    && config.bubble_threshold == Some(0.45)
                    && config.panel_threshold == Some(0.55)
        ));
    }

    #[test]
    fn keeps_profiles_separate_from_active_stage_selection() {
        let config = toml::from_str::<PipelineConfig>(
            r#"
                [detection]
                model = "koharu-layout-highres"

                [processor."koharu-layout-highres"]
                bubble_threshold = 0.6
            "#,
        )
        .unwrap();

        let DetectionModel::KoharuLayoutHighres(profile) = config.detection().unwrap() else {
            panic!("expected the highres profile")
        };
        assert_eq!(profile.bubble_threshold, Some(0.6));
    }

    #[test]
    fn serializes_model_profiles_under_processor() {
        let config = PipelineConfig {
            detection: DetectionModel::KoharuLayoutHighres(KoharuLayoutHighresConfig {
                text_threshold: Some(0.25),
                ..Default::default()
            }),
            ocr: OcrModel::HayaiOcr,
            translation: TranslationConfig::default(),
            inpainting: InpaintingModel::LaMa {},
            processor: ProcessorConfig::default(),
        };
        let document = toml::to_string(&config).unwrap();
        assert!(document.contains("[detection]\nmodel = \"koharu-layout-highres\""));
        assert!(document.contains("[processor.koharu-layout-highres]"));
        assert!(document.contains("[translation]"));
        assert!(document.contains("model = \"hayai-ocr\""));

        let restored = toml::from_str::<PipelineConfig>(&document).unwrap();
        assert!(matches!(restored.ocr, OcrModel::HayaiOcr));
    }
}
