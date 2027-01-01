use std::fmt;

use anyhow::Result;
use koharu_desktop::Desktop;
use koharu_pipeline::PipelineConfig;
use koharu_renderer::TypesettingConfig;
use koharu_secrets::ExposeSecret as _;
use koharu_translator::{Model, ProviderConfig, ProvidersConfig};
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::State;

use super::{ChannelExt as _, Error, canvas::CanvasChannel, project::CurrentProject};
use crate::shortcuts::ShortcutsConfig;

#[derive(Clone, Debug, Serialize, Type)]
pub struct Preferences {
    pub pipeline: PipelineConfig,
    pub providers: ProviderPreferences,
    pub typesetting: TypesettingConfig,
    pub shortcuts: ShortcutsConfig,
}

impl Preferences {
    pub(crate) async fn load() -> Result<Self> {
        // The configs are read and their guards dropped before the credentials
        // are, which await the OS credential store.
        let pipeline = PipelineConfig::load()?.read()?.clone();
        let entries = ProvidersConfig::load()?.read()?.entries();
        let typesetting = TypesettingConfig::load()?.read()?.clone();
        let shortcuts = ShortcutsConfig::load()?.read()?.clone();
        Ok(Self {
            pipeline,
            providers: ProviderPreferences::from_entries(entries).await?,
            typesetting,
            shortcuts,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
pub struct ProviderPreferences {
    pub entries: Vec<ProviderPreference>,
}

#[derive(Clone, Debug, Deserialize, Serialize, Type)]
pub struct ProviderPreference {
    pub name: String,
    pub config: ProviderConfig,
    pub credential: CredentialInput,
}

impl ProviderPreferences {
    async fn from_entries(configs: Vec<ProviderConfig>) -> Result<Self> {
        let mut entries = Vec::with_capacity(configs.len());
        for config in configs {
            let provider = config.provider();
            let key: &'static str = provider.into();
            entries.push(ProviderPreference {
                name: provider.name().to_owned(),
                config,
                credential: CredentialInput::load(key).await?,
            });
        }
        Ok(Self { entries })
    }

    async fn into_config(self) -> Result<ProvidersConfig> {
        let mut configs = Vec::with_capacity(self.entries.len());
        let mut credentials = Vec::with_capacity(self.entries.len());
        for entry in self.entries {
            let key: &'static str = entry.config.provider().into();
            credentials.push((key, entry.credential));
            configs.push(entry.config);
        }
        let config = ProvidersConfig::from_entries(configs)?;
        for (key, credential) in credentials {
            credential.save(key).await?;
        }
        Ok(config)
    }
}

#[derive(Clone, Default, Deserialize, Serialize, Type)]
pub struct CredentialInput {
    pub configured: bool,
    pub value: Option<String>,
    pub clear: bool,
}

impl fmt::Debug for CredentialInput {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CredentialInput")
            .field("configured", &self.configured)
            .field("value", &self.value.as_ref().map(|_| "[REDACTED]"))
            .field("clear", &self.clear)
            .finish()
    }
}

impl CredentialInput {
    async fn load(key: &str) -> Result<Self> {
        Ok(Self {
            configured: koharu_secrets::get(key)
                .await?
                .is_some_and(|secret| !secret.expose_secret().trim().is_empty()),
            value: None,
            clear: false,
        })
    }

    async fn save(self, key: &str) -> Result<()> {
        if self.clear {
            koharu_secrets::delete(key).await?;
        } else if let Some(value) = self.value {
            if value.trim().is_empty() {
                koharu_secrets::delete(key).await?;
            } else {
                koharu_secrets::set(key, value.into()).await?;
            }
        }
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn save_preferences(
    mut pipeline: PipelineConfig,
    providers: ProviderPreferences,
    typesetting: TypesettingConfig,
    shortcuts: ShortcutsConfig,
    desktop: State<'_, Desktop>,
    project: State<'_, CurrentProject>,
    canvas_channel: State<'_, CanvasChannel>,
) -> std::result::Result<Preferences, Error> {
    remember_pipeline_profiles(&mut pipeline);
    let providers = providers.into_config().await?;
    // The config handles are dropped before anything is awaited.
    let default_font_changed = {
        let pipeline_config = PipelineConfig::load()?;
        let providers_config = ProvidersConfig::load()?;
        let typesetting_config = TypesettingConfig::load()?;
        let shortcuts_config = ShortcutsConfig::load()?;
        {
            let mut current = pipeline_config.write()?;
            *current = pipeline;
            current.save()?;
        }
        {
            let mut current = providers_config.write()?;
            *current = providers;
            current.save()?;
        }
        let default_font_changed = {
            let mut current = typesetting_config.write()?;
            let changed = current.default_font != typesetting.default_font;
            *current = typesetting;
            current.save()?;
            changed
        };
        {
            let mut current = shortcuts_config.write()?;
            *current = shortcuts;
            current.save()?;
        }
        default_font_changed
    };
    if default_font_changed {
        let shown = project
            .project
            .lock()
            .await
            .as_ref()
            .map(|project| (project.snapshot(), project.active_page()));
        if let Some((snapshot, page)) = shown {
            desktop.redraw(&snapshot, page).await?;
            canvas_channel.channel.publish(desktop.canvas_state());
        }
    }
    let preferences = Preferences::load().await?;
    Ok(preferences)
}

fn remember_pipeline_profiles(config: &mut PipelineConfig) {
    let koharu_pipeline::DetectionModel::KoharuLayout3(settings) = &config.detection;
    config.processor.koharu_layout_3 = Some(settings.clone());
}

#[tauri::command]
pub(crate) async fn get_preferences() -> std::result::Result<Preferences, Error> {
    Ok(Preferences::load().await?)
}

#[tauri::command]
pub(crate) async fn get_translation_models() -> std::result::Result<Vec<Model>, Error> {
    Ok(koharu_translator::Translator::models().await?)
}
