use koharu_renderer::{
    FontFamily as RenderFontFamily, FontRange as RenderFontRange, FontStyle as RenderFontStyle,
};
use koharu_scene::FontStyle;
use serde::Serialize;
use specta::Type;
use tauri::{State, ipc::IpcResponse};

use super::Error;
use koharu_desktop::Desktop;

#[derive(Clone, Debug, Serialize, Type)]
pub struct FontFamily {
    pub name: String,
    pub metadata: FontMetadata,
    pub faces: Vec<FontFace>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct FontMetadata {
    pub primary_script: Option<String>,
    pub languages: Vec<String>,
    pub category: Option<String>,
    pub purposes: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct FontFace {
    pub postscript_name: String,
    pub weight: u16,
    pub weight_range: Option<FontRange>,
    pub style: FontStyle,
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
pub struct FontRange {
    pub minimum: u16,
    pub maximum: u16,
}

#[derive(Type)]
#[specta(transparent)]
pub(crate) struct FontPreviewBytes(#[specta(type = Vec<u8>)] Vec<u8>);

impl IpcResponse for FontPreviewBytes {
    fn body(self) -> tauri::Result<tauri::ipc::InvokeResponseBody> {
        Ok(self.0.into())
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_fonts(
    desktop: State<'_, Desktop>,
) -> std::result::Result<Vec<FontFamily>, Error> {
    Ok(desktop
        .renderer()
        .available_fonts()
        .await?
        .into_iter()
        .map(FontFamily::from)
        .collect())
}

impl From<RenderFontFamily> for FontFamily {
    fn from(family: RenderFontFamily) -> Self {
        Self {
            name: family.name,
            metadata: FontMetadata {
                primary_script: family.metadata.primary_script,
                languages: family.metadata.languages,
                category: family.metadata.category,
                purposes: family.metadata.purposes,
            },
            faces: family
                .faces
                .into_iter()
                .map(|face| FontFace {
                    postscript_name: face.post_script_name,
                    weight: face.weight,
                    weight_range: face.weight_range.map(FontRange::from),
                    style: match face.style {
                        RenderFontStyle::Normal => FontStyle::Normal,
                        RenderFontStyle::Italic => FontStyle::Italic,
                        RenderFontStyle::Oblique => FontStyle::Oblique,
                    },
                })
                .collect(),
        }
    }
}

impl From<RenderFontRange> for FontRange {
    fn from(value: RenderFontRange) -> Self {
        Self {
            minimum: value.minimum,
            maximum: value.maximum,
        }
    }
}

#[tauri::command]
#[specta::specta]
pub(crate) async fn get_font_preview(
    family_name: String,
    desktop: State<'_, Desktop>,
) -> std::result::Result<FontPreviewBytes, Error> {
    let renderer = desktop.renderer();
    let rasterizer = desktop.rasterizer().await?;
    Ok(FontPreviewBytes(
        renderer.font_preview(&family_name, rasterizer).await?,
    ))
}
