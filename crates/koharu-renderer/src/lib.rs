//! Retained rendering of one semantic Koharu page.

mod bubble;
mod config;
mod error;
mod fonts;
mod frame;
mod images;
mod layout;
mod renderer;
mod script;
mod segment;
mod shape;
mod text_renderer;
mod texture;
mod types;

pub use config::TypesettingConfig;
pub use error::{Error, Result};
pub use frame::{
    Frame, ImageKind, ImageMetadata, Layer, LayerKind, Presentation, RasterImage, RenderBounds,
    RenderDependency, RenderDiagnostic, RetentionStats, TextMetadata,
};
pub use layout::WritingMode;
pub use renderer::{MAX_SURFACE_DIMENSION, MAX_SURFACE_PIXELS, Renderer};
pub use texture::Texture;
pub use types::{FontFace, FontFamily, FontMetadata, FontRange, FontSource, FontStyle, TextAlign};

pub(crate) use layout::{HyphenationPolicy, LayoutRun, TextLayout};
