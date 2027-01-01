use serde::{Deserialize, Serialize};
use specta::Type;

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, Type)]
#[serde(default)]
pub struct TypesettingConfig {
    /// Draws the text that has no font of its own.
    pub default_font: String,
    pub favourite_fonts: Vec<String>,
}

impl Default for TypesettingConfig {
    fn default() -> Self {
        Self {
            default_font: "CCWildWords".to_owned(),
            favourite_fonts: Vec::new(),
        }
    }
}

impl TypesettingConfig {
    pub fn load() -> anyhow::Result<koharu_config::Config<Self>> {
        koharu_config::load("typesetting")
    }
}
