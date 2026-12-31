//! Portable prepared frames and shared Vello/WGPU composition.

mod brush;
mod compositor;
mod error;
mod frame;
#[cfg(feature = "native")]
mod native;
mod prepared;
mod warp;

pub use brush::{BrushSample, BrushView};
pub use compositor::{
    CompositionCommand, DEFAULT_RASTER_CACHE_BUDGET_BYTES, DrawMask, GpuCompositor, RasterDraw,
};
pub use error::{Error, Result};
pub use frame::{Frame, Layer, RasterImage, RasterTile};
#[cfg(feature = "native")]
pub use native::{DownsampleFilter, Raster, RasterOptions, Rasterizer};
pub use prepared::{
    Bounds, BrushRun, FillRule, LayerId, LayerKind, PREPARED_FRAME_MANIFEST_VERSION,
    PREPARED_IMAGE_FILL_MAX_SIDE, PREPARED_RASTER_TILE_DIMENSION, PREPARED_RESOURCE_FORMAT_VERSION,
    PathElement, Point, PreparedContent, PreparedElementFrame, PreparedErase, PreparedEraseStroke,
    PreparedFrame, PreparedFrameBundle, PreparedFrameManifest, PreparedGlyph, PreparedGlyphRun,
    PreparedImageFill, PreparedLayer, PreparedPath, PreparedRaster, PreparedRasterTile,
    PreparedResource, PreparedResourceKind, PreparedResourcePacket, PreparedResourceRef,
    PreparedResourceStore, PreparedScene, PreparedSceneCommand, Presentation, ResourceId, Revision,
    brush_runs,
};
pub use warp::PreparedWarp;
