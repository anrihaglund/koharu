//! Persisted component values grouped by the responsibility that owns them.
//!
//! This module contains data and local validation only. Cross-component
//! document rules belong to `schema`; resolved views and edit intents belong
//! to `document`.

mod analysis;
mod assets;
mod erase;
mod groups;
mod layers;
mod provenance;
mod spatial;
mod structure;
mod text;
mod warp;

pub use analysis::{
    DetectionAnalysis, DetectionLabel, OcrAnalysis, Region, RegionKind, TextDirection,
};
pub(crate) use assets::Assets;
pub use assets::{Asset, AssetInput, AssetMetadata, AssetRole};
pub use erase::{EraseStroke, TEXT_ERASE_EXTENSION, TextErasure};
pub use groups::{Group, TextGroup};
pub use layers::{
    FontStyle, RasterLayer, RasterLayerKind, TEXT_FILL_EXTENSION, TEXT_FILL_ROLE,
    TEXT_STROKE_FILL_EXTENSION, TEXT_STROKE_FILL_ROLE, TEXT_TRACKING_EXTENSION, TextAlignment,
    TextLayout, TextLayoutKind, Typography, WritingMode,
};
pub use provenance::{Authored, Generation, Origin};
pub use spatial::{Geometry, Point, Visibility};
pub use structure::{EntityOrigin, Page, PageDraft, Project, Relation, RelationKind};
pub use text::{LanguageTag, SourceText, TextContent, TextRole, Translation};
pub use warp::{TEXT_WARP_EXTENSION, TextWarp};
