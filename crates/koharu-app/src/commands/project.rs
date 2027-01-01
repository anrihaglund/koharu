use std::{collections::HashSet, io::Cursor, path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result, bail};
use image::{DynamicImage, ImageFormat, RgbaImage};
use koharu_desktop::Frame;
use koharu_pipeline::LetteringRemoval;
use koharu_renderer::Renderer;
use koharu_scene::{
    AssetInput, AssetMetadata, AssetRole, At, Authored, Commit, EntityId, EntityOrigin,
    EraseStroke, FitsTo, Geometry as SceneGeometry, Group as SceneGroup, Origin, PageDraft,
    Point as ScenePoint, Presents, RasterLayer as SceneRasterLayer, RasterLayerKind,
    RecognizedFrom, Region as SceneRegion, RegionSpec, RemovePolicy, Revision, Session, Snapshot,
    SourceText as SceneSourceText, TEXT_ERASE_EXTENSION, TEXT_FILL_EXTENSION, TEXT_FILL_ROLE,
    TEXT_STROKE_FILL_EXTENSION, TEXT_STROKE_FILL_ROLE, TEXT_TRACKING_EXTENSION,
    TEXT_WARP_EXTENSION, TextErasure, TextGroup as SceneTextGroup, TextLayout as SceneTextLayout,
    TextLayoutKind, TextRegion, TextWarp, Translation as SceneTranslation,
    Typography as SceneTypography, Visibility as SceneVisibility,
};
use serde::Serialize;
use specta::Type;
use tokio::sync::Mutex;

use super::{
    canvas::{BrushPoint, Point, check_stroke},
    editing::{GeometryUpdate, TypographyUpdate},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RasterStrokeMode {
    Paint,
    Erase,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ProjectInfo {
    pub name: String,
    pub revision: Revision,
    pub active_page: Option<EntityId>,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct ProjectSummary {
    pub name: String,
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
pub struct PageSize {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct PageSummary {
    pub id: EntityId,
    pub label: String,
    pub size: PageSize,
    pub source_asset: Option<String>,
    #[specta(type = f64)]
    pub layer_count: usize,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct Page {
    pub id: EntityId,
    pub label: String,
    pub size: PageSize,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, Serialize, Type)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Layer {
    Group {
        id: EntityId,
        parent: Option<EntityId>,
        visibility: LayerVisibility,
        name: String,
        role: Option<GroupRole>,
    },
    Text {
        id: EntityId,
        parent: Option<EntityId>,
        geometry: Option<Geometry>,
        angle_degrees: Option<f32>,
        visibility: LayerVisibility,
        content: Box<TextContent>,
        typography: Option<Typography>,
        layout: TextLayoutKind,
        automatic_region: Option<EntityId>,
    },
    Raster {
        id: EntityId,
        parent: Option<EntityId>,
        visibility: LayerVisibility,
        image: Option<String>,
        name: String,
        kind: RasterLayerKind,
    },
    Image {
        id: EntityId,
        parent: Option<EntityId>,
        geometry: Geometry,
        visibility: LayerVisibility,
        image: String,
    },
    Artwork {
        id: EntityId,
        parent: Option<EntityId>,
        geometry: Geometry,
        visibility: LayerVisibility,
        image: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum GroupRole {
    Text,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct TextContent {
    pub id: EntityId,
    pub source: Option<SourceText>,
    pub translation: Option<Translation>,
    pub role: Option<String>,
    pub source_region: Option<EntityId>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct Geometry {
    pub points: Vec<Point>,
}

#[derive(Clone, Copy, Debug, Serialize, Type)]
pub struct LayerVisibility {
    pub visible: bool,
    pub opacity: f32,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct SourceText {
    pub text: String,
    pub language: Option<String>,
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct Translation {
    pub text: String,
    pub language: Option<String>,
}

#[derive(Clone, Debug, serde::Deserialize, Serialize, Type)]
pub struct Typography {
    pub preferred_font: Option<String>,
    pub font_weight: Option<u16>,
    pub font_style: Option<koharu_scene::FontStyle>,
    pub size: Option<f32>,
    pub auto_fit: bool,
    pub color: Option<[u8; 4]>,
    pub stroke_color: Option<[u8; 4]>,
    pub stroke_width: Option<f32>,
    pub alignment: Option<koharu_scene::TextAlignment>,
    pub writing_mode: Option<koharu_scene::WritingMode>,
    /// Extra space after every letter, in thousandths of the font size.
    pub tracking: i32,
    /// Whether an image paints the text. Read-only: edits never change it.
    #[serde(default)]
    pub fill_image: bool,
    /// Whether an image paints the border. Read-only: edits never change it.
    #[serde(default)]
    pub stroke_image: bool,
    /// The mesh that bends the text, if any. Read-only: edits never change it; use
    /// `set_text_warp`.
    #[serde(default)]
    pub warp: Option<TextWarp>,
    /// Whether the eraser has been used on the text. Read-only: use `erase_text`
    /// and `reset_text`.
    #[serde(default)]
    pub erased: bool,
}

pub(crate) struct CurrentProject {
    pub(crate) project: Mutex<Option<Project>>,
}

#[derive(Clone)]
pub(crate) struct ProjectLibrary {
    root: PathBuf,
}

impl ProjectLibrary {
    pub(crate) fn new() -> Result<Self> {
        let root = dirs::document_dir()
            .context("the Documents directory is unavailable")?
            .join("KoharuFork");
        std::fs::create_dir_all(&root)
            .with_context(|| format!("failed to create {}", root.display()))?;
        Ok(Self { root })
    }

    pub(crate) fn list(&self) -> Result<Vec<ProjectSummary>> {
        // Lists both container generations: the single-file `.khr` database and
        // the pre-container `.khrproj` folder (opened once, then converted).
        let mut projects = std::fs::read_dir(&self.root)
            .with_context(|| format!("failed to read {}", self.root.display()))?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| {
                let path = entry.path();
                let extension = path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .map(|extension| extension.to_ascii_lowercase());
                let (is_project, last_used) = match extension.as_deref() {
                    Some("khr") => {
                        let last_used = std::fs::metadata(&path)
                            .ok()
                            .and_then(|metadata| metadata.modified().ok())
                            .unwrap_or(std::time::UNIX_EPOCH);
                        (path.is_file(), last_used)
                    }
                    Some("khrproj") if path.is_dir() => {
                        let is_project = path.join("state-a.khr").is_file()
                            || path.join("state-b.khr").is_file();
                        let last_used = ["state-a.khr", "state-b.khr"]
                            .into_iter()
                            .filter_map(|file| {
                                std::fs::metadata(path.join(file)).ok()?.modified().ok()
                            })
                            .max()
                            .unwrap_or(std::time::UNIX_EPOCH);
                        (is_project, last_used)
                    }
                    _ => (false, std::time::UNIX_EPOCH),
                };
                if !is_project {
                    return None;
                }
                let name = path.file_stem()?.to_str()?.to_owned();
                Some((last_used, ProjectSummary { name }))
            })
            .collect::<Vec<_>>();
        projects.sort_unstable_by(|(left_used, left), (right_used, right)| {
            right_used
                .cmp(left_used)
                .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
        });
        Ok(projects.into_iter().map(|(_, project)| project).collect())
    }

    pub(crate) async fn create(&self, name: &str) -> Result<Project> {
        let (name, path) = self.resolve(name)?;
        if self.exists(&name) {
            bail!("a project named {name:?} already exists");
        }
        self.check_length(&name)?;
        Project::create(name, path).await
    }

    pub(crate) async fn open(&self, name: &str) -> Result<Project> {
        let (name, path) = self.resolve(name)?;
        // A pre-container folder opens once, converting to a single-file
        // `.khr` in place (the folder is retired to a `.backup`).
        let path = if !path.is_file() {
            let legacy = self.root.join(format!("{name}.khrproj"));
            if legacy.is_dir() { legacy } else { path }
        } else {
            path
        };
        Project::open(name, path).await
    }

    pub(crate) fn delete(&self, name: &str) -> Result<()> {
        let (name, path) = self.resolve(name)?;
        let legacy = self.root.join(format!("{name}.khrproj"));
        if path.is_file() {
            // Or its journal is left for the next project of this name. A file
            // too broken to settle can still be deleted.
            koharu_storage::settle(&path).ok();
            std::fs::remove_file(&path)
                .with_context(|| format!("failed to delete {}", path.display()))?;
            self.remove_sidecars(&name);
        } else if legacy.is_dir() {
            std::fs::remove_dir_all(&legacy)
                .with_context(|| format!("failed to delete {}", legacy.display()))?;
        } else {
            bail!("project {name:?} does not exist");
        }
        Ok(())
    }

    /// Removes what a settled project can leave beside where its file was: an emptied
    /// journal, and the lock file of older builds.
    fn remove_sidecars(&self, name: &str) {
        for suffix in ["khr-journal", "khr.lock"] {
            std::fs::remove_file(self.root.join(format!("{name}.{suffix}"))).ok();
        }
    }

    fn exists(&self, name: &str) -> bool {
        self.root.join(format!("{name}.khr")).exists()
            || self.root.join(format!("{name}.khrproj")).exists()
    }

    /// Renames a closed project's file (or pre-container folder). Callers close
    /// the project first: an open `.khr` holds an exclusive SQLite lock.
    pub(crate) fn rename(&self, name: &str, new_name: &str) -> Result<()> {
        let (name, path) = self.resolve(name)?;
        let new_name = validate_project_name(new_name)?;
        if new_name == name {
            return Ok(());
        }
        // A change of letter case alone points at the same file on Windows.
        if new_name.to_lowercase() != name.to_lowercase() && self.exists(&new_name) {
            bail!("a project named {new_name:?} already exists");
        }
        self.check_length(&new_name)?;
        let legacy = self.root.join(format!("{name}.khrproj"));
        if path.is_file() {
            koharu_storage::settle(&path)?;
            let target = self.root.join(format!("{new_name}.khr"));
            std::fs::rename(&path, &target)
                .with_context(|| format!("failed to rename {}", path.display()))?;
            self.remove_sidecars(&name);
        } else if legacy.is_dir() {
            let target = self.root.join(format!("{new_name}.khrproj"));
            std::fs::rename(&legacy, &target)
                .with_context(|| format!("failed to rename {}", legacy.display()))?;
        } else {
            bail!("project {name:?} does not exist");
        }
        Ok(())
    }

    /// Copies a closed project under a free "<name> copy" name and returns it.
    /// The copy keeps the original's internal document id; the app opens one
    /// project at a time, so the two never meet.
    pub(crate) fn duplicate(&self, name: &str) -> Result<String> {
        let (name, path) = self.resolve(name)?;
        let copy = (1u32..)
            .map(|number| match number {
                1 => format!("{name} copy"),
                number => format!("{name} copy {number}"),
            })
            .find(|candidate| !self.exists(candidate))
            .context("no free name for the copy")?;
        self.check_length(&copy)?;
        let legacy = self.root.join(format!("{name}.khrproj"));
        if path.is_file() {
            // Stage under a name `list` ignores, so a partial copy never shows up.
            let staged = self.root.join(format!("{copy}.khr.copying"));
            let target = self.root.join(format!("{copy}.khr"));
            koharu_storage::settle(&path)?;
            let result = std::fs::copy(&path, &staged)
                .and_then(|_| std::fs::rename(&staged, &target))
                .with_context(|| format!("failed to copy {}", path.display()));
            if result.is_err() {
                std::fs::remove_file(&staged).ok();
            }
            result?;
        } else if legacy.is_dir() {
            let target = self.root.join(format!("{copy}.khrproj"));
            let result = copy_directory(&legacy, &target);
            if result.is_err() {
                std::fs::remove_dir_all(&target).ok();
            }
            result?;
        } else {
            bail!("project {name:?} does not exist");
        }
        Ok(copy)
    }

    /// Refuses a name for a new file that could then never be opened: SQLite
    /// takes no path of [`MAX_PATH`] or longer, and its journal's is the longest.
    fn check_length(&self, name: &str) -> Result<()> {
        const MAX_PATH: usize = 260;
        let units = |path: PathBuf| path.to_string_lossy().encode_utf16().count();
        let journal = units(self.root.join(format!("{name}.khr-journal")));
        if journal >= MAX_PATH {
            let spare = MAX_PATH - 1;
            let limit = spare.saturating_sub(journal - name.encode_utf16().count());
            bail!("the project name is too long: {limit} characters is the most that fits here");
        }
        Ok(())
    }

    fn resolve(&self, name: &str) -> Result<(String, PathBuf)> {
        let name = validate_project_name(name)?;
        Ok((name.clone(), self.root.join(format!("{name}.khr"))))
    }
}

const RECENT_COLORS_KEY: &str = "recent_colors";
const RECENT_COLORS_LIMIT: usize = 8;

/// `#RRGGBB` or `#RRGGBBAA`, upper-cased; anything else is not a colour.
fn normalize_color(color: &str) -> Option<String> {
    let color = color.to_ascii_uppercase();
    let digits = color.strip_prefix('#')?;
    (matches!(digits.len(), 6 | 8) && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then_some(color)
}

pub(crate) struct Project {
    pub(crate) session: Session,
    pub(crate) name: String,
    pub(crate) active_page: Option<EntityId>,
    pub(crate) undo: Vec<Vec<Revision>>,
    pub(crate) redo: Vec<Vec<Revision>>,
}

impl Project {
    pub(crate) async fn create(name: String, path: PathBuf) -> Result<Self> {
        let session = Session::create(&path)
            .await
            .with_context(|| format!("failed to create {}", path.display()))?;
        Ok(Self::new(session, name))
    }

    pub(crate) async fn open(name: String, path: PathBuf) -> Result<Self> {
        let session = Session::open(&path)
            .await
            .with_context(|| format!("failed to open {}", path.display()))?;
        // A fresh session has no undo history, so every blob the saved scene
        // no longer references is left over from an earlier session (or a
        // crash). Only the file's size is at stake, so a failure is not fatal.
        match session.collect_garbage().await {
            Ok(report) if report.blobs > 0 => tracing::info!(
                project = %name,
                blobs = report.blobs,
                bytes = report.bytes,
                "collected unreferenced blobs on open"
            ),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(project = %name, %error, "garbage collection on open failed");
            }
        }
        let mut project = Self::new(session, name);
        project.show_toggled_layers().await?;
        Ok(project)
    }

    /// Hiding the text or the cleanup layer lasts until the project is closed: it
    /// opens with both shown.
    async fn show_toggled_layers(&mut self) -> Result<()> {
        let snapshot = self.snapshot();
        let mut hidden = Vec::new();
        for page in snapshot.pages() {
            for layer in snapshot.children(page.id())? {
                let toggled = snapshot.component::<SceneTextGroup>(layer)?.is_some()
                    || snapshot
                        .component::<SceneRasterLayer>(layer)?
                        .is_some_and(|raster| raster.kind == RasterLayerKind::Cleanup);
                if toggled && !Self::layer_visibility(&snapshot, layer)?.visible {
                    hidden.push(layer);
                }
            }
        }
        if !hidden.is_empty() {
            self.set_visibility(hidden, Some(true), None).await?;
        }
        Ok(())
    }

    /// Ends the project: forgets its undo history, then collects the blobs
    /// that history was keeping alive and compacts the file. It returns once
    /// the file is released. Failing only leaves the file larger than needed,
    /// and the next open collects again.
    pub(crate) async fn close(self) {
        let name = self.name;
        match self.session.close().await {
            Ok(report) if report.blobs > 0 => tracing::info!(
                project = %name,
                blobs = report.blobs,
                bytes = report.bytes,
                "collected unreferenced blobs on close"
            ),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(project = %name, %error, "garbage collection on close failed");
            }
        }
    }

    fn new(session: Session, name: String) -> Self {
        let active_page = session.snapshot().pages().next().map(|page| page.id());
        Self {
            session,
            name,
            active_page,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        self.session.snapshot()
    }

    /// Tells this project from any other that may be open later. A copy keeps
    /// its original's document id, and a new project can take an old name.
    pub(crate) fn identity(&self) -> (String, koharu_scene::ProjectId) {
        (self.name.clone(), self.session.project_id())
    }

    /// The colour history of this project, newest first. It lives in the
    /// `.khr` beside the scene, so it is neither undoable nor shared with
    /// other projects.
    pub(crate) async fn recent_colors(&self) -> Result<Vec<String>> {
        let stored = self.session.meta(RECENT_COLORS_KEY).await?;
        Ok(stored
            .and_then(|json| serde_json::from_str::<Vec<String>>(&json).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|color| normalize_color(&color))
            .take(RECENT_COLORS_LIMIT)
            .collect())
    }

    /// Moves `color` to the front of the history (a partial colour code is
    /// ignored) and returns the new history.
    pub(crate) async fn remember_color(&self, color: &str) -> Result<Vec<String>> {
        let mut colors = self.recent_colors().await?;
        let Some(color) = normalize_color(color) else {
            return Ok(colors);
        };
        colors.retain(|existing| *existing != color);
        colors.insert(0, color);
        colors.truncate(RECENT_COLORS_LIMIT);
        self.session
            .set_meta(RECENT_COLORS_KEY, &serde_json::to_string(&colors)?)
            .await?;
        Ok(colors)
    }

    pub(crate) fn revision(&self) -> Revision {
        self.snapshot().revision()
    }

    pub(crate) fn active_page(&self) -> Option<EntityId> {
        self.active_page
    }

    pub(crate) fn select_page(&mut self, page: EntityId) -> Result<()> {
        self.snapshot().page(page)?;
        self.active_page = Some(page);
        Ok(())
    }

    pub(crate) fn reconcile_page(&mut self) {
        let snapshot = self.snapshot();
        if self
            .active_page
            .is_none_or(|page| snapshot.page(page).is_err())
        {
            self.active_page = snapshot.pages().next().map(|page| page.id());
        }
    }

    pub(crate) fn info(&self) -> ProjectInfo {
        ProjectInfo {
            name: self.name.clone(),
            revision: self.revision(),
            active_page: self.active_page,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
        }
    }

    pub(crate) fn pages(snapshot: &Snapshot) -> Result<Vec<PageSummary>> {
        snapshot
            .pages()
            .map(|page| {
                let value = page.page()?;
                let source_asset = Self::asset_id(snapshot, page.id(), "source")?;
                let layer_count = snapshot
                    .descendants(page.id())?
                    .map(|entity| Self::is_content_layer(snapshot, entity.id()))
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .filter(|present| *present)
                    .count()
                    + usize::from(source_asset.is_some());
                Ok(PageSummary {
                    id: page.id(),
                    label: value.label,
                    size: PageSize {
                        width: value.width,
                        height: value.height,
                    },
                    source_asset,
                    layer_count,
                })
            })
            .collect()
    }

    pub(crate) async fn rename_page(&mut self, page: EntityId, label: String) -> Result<Commit> {
        let snapshot = self.snapshot();
        let current = snapshot.page(page)?.page()?;
        let patch = snapshot.patch(|edit| {
            edit.set_page(page, PageDraft::new(label, current.width, current.height))
        })?;
        self.commit(patch).await
    }

    pub(crate) async fn delete_pages(&mut self, pages: Vec<EntityId>) -> Result<Commit> {
        let snapshot = self.snapshot();
        let pages = Self::unique_roots(&snapshot, pages)?;
        let patch = snapshot.patch(|edit| {
            for page in pages {
                edit.remove_entity(page, RemovePolicy::Cascade)?;
            }
            Ok(())
        })?;
        self.commit(patch).await
    }

    pub(crate) async fn move_page(&mut self, page: EntityId, index: usize) -> Result<Commit> {
        let snapshot = self.snapshot();
        let siblings = snapshot.pages().map(|page| page.id()).collect::<Vec<_>>();
        let at = Self::placement(&siblings, page, index);
        let patch = snapshot.patch(|edit| edit.move_entity(page, None, at))?;
        self.commit(patch).await
    }

    pub(crate) async fn add_point_text(
        &mut self,
        page: EntityId,
        point: Point,
    ) -> Result<(Commit, EntityId)> {
        if !point.x.is_finite() || !point.y.is_finite() {
            bail!("text position must contain finite coordinates");
        }
        let value = self.snapshot().page(page)?.page()?;
        if point.x < 0.0 || point.y < 0.0 || point.x >= value.width || point.y >= value.height {
            bail!("text position must be inside the page");
        }
        self.add_text(
            page,
            Frame {
                x: point.x as f32,
                y: point.y as f32,
                width: (value.width - point.x).clamp(1.0, 320.0) as f32,
                height: (value.height - point.y).clamp(1.0, 120.0) as f32,
                angle_degrees: 0.0,
            },
            TextLayoutKind::Point,
        )
        .await
    }

    pub(crate) async fn add_text_box(
        &mut self,
        page: EntityId,
        frame: Frame,
    ) -> Result<(Commit, EntityId)> {
        self.add_text(page, frame, TextLayoutKind::Paragraph).await
    }

    async fn add_text(
        &mut self,
        page: EntityId,
        frame: Frame,
        kind: TextLayoutKind,
    ) -> Result<(Commit, EntityId)> {
        let snapshot = self.snapshot();
        let geometry = Self::geometry_from_frame(frame)?;
        let mut layer = None;
        let patch = snapshot.patch(|edit| {
            let content = edit.add_text_content(page, At::End)?;
            edit.set(
                content,
                &SceneSourceText {
                    text: Authored::user(String::new()),
                    language: None,
                },
            )?;
            let added_layer = edit.add_text_layer(
                page,
                At::End,
                content,
                &SceneTextLayout {
                    origin: Origin::User,
                    kind,
                    angle_degrees: Some(frame.angle_degrees),
                },
            )?;
            layer = Some(added_layer);
            edit.set(added_layer, &geometry)?;
            edit.set(
                added_layer,
                &SceneTypography {
                    origin: Origin::User,
                    preferred_font: None,
                    font_weight: None,
                    font_style: None,
                    size: None,
                    auto_fit: true,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: None,
                    extensions: Default::default(),
                },
            )?;
            Ok(())
        })?;
        Ok((
            self.commit(patch).await?,
            layer.expect("text layer was added while building the patch"),
        ))
    }

    /// A user-drawn OCR box: a user-owned text region and layer with no source text yet,
    /// so the OCR stage reads the box and translation can follow, without detection.
    pub(crate) async fn add_ocr_box(
        &mut self,
        page: EntityId,
        frame: Frame,
    ) -> Result<(Commit, EntityId)> {
        let snapshot = self.snapshot();
        let geometry = Self::geometry_from_frame(frame)?;
        let mut layer = None;
        let patch = snapshot.patch(|edit| {
            let region = edit.add_analysis_region::<TextRegion>(page, At::End, &geometry, None)?;
            let content = edit.add_text_content(page, At::End)?;
            let added_layer = edit.add_text_layer(
                page,
                At::End,
                content,
                &SceneTextLayout {
                    origin: Origin::User,
                    kind: TextLayoutKind::Paragraph,
                    angle_degrees: None,
                },
            )?;
            edit.set(
                added_layer,
                &SceneTypography {
                    origin: Origin::User,
                    preferred_font: None,
                    font_weight: None,
                    font_style: None,
                    size: None,
                    auto_fit: true,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: None,
                    extensions: Default::default(),
                },
            )?;
            edit.relate::<RecognizedFrom>(content, region)?;
            edit.relate::<FitsTo>(added_layer, region)?;
            layer = Some(added_layer);
            Ok(())
        })?;
        Ok((
            self.commit(patch).await?,
            layer.expect("OCR box layer was added while building the patch"),
        ))
    }

    pub(crate) async fn set_source_text(
        &mut self,
        layer: EntityId,
        text: String,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let content = Self::text_content(&snapshot, layer)?;
        let language = snapshot
            .component::<SceneSourceText>(content)?
            .and_then(|source| source.language);
        let patch = snapshot.patch(|edit| {
            edit.promote_entity_to_user(layer)?;
            edit.promote_entity_to_user(content)?;
            edit.set(
                content,
                &SceneSourceText {
                    text: Authored::user(text),
                    language,
                },
            )
        })?;
        self.commit(patch).await
    }

    pub(crate) async fn set_translation(
        &mut self,
        layer: EntityId,
        text: Option<String>,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let content = Self::text_content(&snapshot, layer)?;
        let language = snapshot
            .component::<SceneTranslation>(content)?
            .and_then(|translation| translation.language);
        let patch = snapshot.patch(|edit| {
            edit.promote_entity_to_user(layer)?;
            edit.promote_entity_to_user(content)?;
            match text {
                Some(text) => edit.set(
                    content,
                    &SceneTranslation {
                        text: Authored::user(text),
                        language,
                    },
                ),
                None => edit.remove::<SceneTranslation>(content),
            }
        })?;
        self.commit(patch).await
    }

    pub(crate) async fn set_typography(
        &mut self,
        updates: Vec<TypographyUpdate>,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let updates = updates
            .into_iter()
            .map(|update| {
                let content = Self::text_content(&snapshot, update.layer)?;
                // The inspector never sends extensions, so keep what the layer has (an image fill).
                let mut extensions = snapshot
                    .component::<SceneTypography>(update.layer)?
                    .map(|existing| existing.extensions)
                    .unwrap_or_default();
                match update.typography.tracking.clamp(TRACKING_MIN, TRACKING_MAX) {
                    0 => extensions.remove(TEXT_TRACKING_EXTENSION),
                    tracking => {
                        extensions.insert(TEXT_TRACKING_EXTENSION.to_owned(), tracking.to_string())
                    }
                };
                Ok((update, content, extensions))
            })
            .collect::<Result<Vec<_>>>()?;
        let patch = snapshot.patch(|edit| {
            for (update, content, extensions) in updates {
                edit.promote_entity_to_user(update.layer)?;
                edit.promote_entity_to_user(content)?;
                // A manual intent without a usable size is not representable
                // (the scene rejects auto_fit=false with no size), so a bad or
                // missing size falls back to the auto-fit default instead of
                // failing the whole patch with "typography intent is invalid".
                let size = update
                    .typography
                    .size
                    .filter(|size| size.is_finite() && *size > 0.0);
                let auto_fit = update.typography.auto_fit || size.is_none();
                let font_weight = update
                    .typography
                    .font_weight
                    .filter(|weight| (1..=1000).contains(weight));
                edit.set(
                    update.layer,
                    &SceneTypography {
                        origin: Origin::User,
                        preferred_font: update.typography.preferred_font,
                        font_weight,
                        font_style: update.typography.font_style,
                        size,
                        auto_fit,
                        color: update.typography.color,
                        stroke_color: update.typography.stroke_color,
                        stroke_width: update.typography.stroke_width,
                        alignment: update.typography.alignment,
                        writing_mode: update.typography.writing_mode,
                        extensions,
                    },
                )?;
            }
            Ok(())
        })?;
        self.commit(patch).await
    }

    /// Paints the glyphs (or, with `stroke`, the border) of every given text layer with a
    /// PNG `(bytes, width, height)`, or with their own color again when `image` is `None`.
    /// All layers change in one commit, so it is one undo step.
    pub(crate) async fn set_text_fill(
        &mut self,
        layers: Vec<EntityId>,
        stroke: bool,
        image: Option<(Vec<u8>, u32, u32)>,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let (extension, role) = if stroke {
            (TEXT_STROKE_FILL_EXTENSION, TEXT_STROKE_FILL_ROLE)
        } else {
            (TEXT_FILL_EXTENSION, TEXT_FILL_ROLE)
        };
        let role = AssetRole::new(role)?;
        let mut targets = Vec::with_capacity(layers.len());
        for layer in layers {
            Self::text_content(&snapshot, layer)?;
            let typography = snapshot
                .component::<SceneTypography>(layer)?
                .unwrap_or_else(|| SceneTypography {
                    origin: Origin::User,
                    preferred_font: None,
                    font_weight: None,
                    font_style: None,
                    size: None,
                    auto_fit: true,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: None,
                    extensions: Default::default(),
                });
            let had_image = snapshot.asset(layer, &role)?.is_some();
            targets.push((layer, typography, had_image));
        }
        let patch = snapshot.patch(|edit| {
            for (layer, mut typography, had_image) in targets {
                edit.promote_entity_to_user(layer)?;
                // A pipeline's writing direction is only a hint; see `set_text_warp`.
                if !matches!(typography.origin, Origin::User) {
                    typography.writing_mode = None;
                }
                typography.origin = Origin::User;
                match &image {
                    Some((bytes, width, height)) => {
                        // A fresh value every time, so the layer redraws even for the same file.
                        if stroke {
                            // A border with no width or a transparent color draws nothing.
                            if typography.stroke_width.is_none_or(|width| width <= 0.0) {
                                typography.stroke_width = Some(0.5);
                            }
                            if let Some(color) = &mut typography.stroke_color {
                                color[3] = u8::MAX;
                            }
                        }
                        typography
                            .extensions
                            .insert(extension.to_owned(), format!("image:{}", EntityId::new()));
                        edit.set_asset(
                            layer,
                            &role,
                            AssetInput::new(
                                bytes.clone(),
                                "image/png",
                                AssetMetadata {
                                    width: Some(*width),
                                    height: Some(*height),
                                    attributes: Default::default(),
                                },
                            ),
                        )?;
                    }
                    None => {
                        typography.extensions.remove(extension);
                        if had_image {
                            edit.remove_asset(layer, &role)?;
                        }
                    }
                }
                edit.set(layer, &typography)?;
            }
            Ok(())
        })?;
        self.commit(patch).await
    }

    /// Bends the text of every given layer by `warp` (a mesh over each layer's own
    /// frame), or straightens it again with `None`. The page image and every other
    /// layer are untouched. All layers change in one commit, so it is one undo step.
    pub(crate) async fn set_text_warp(
        &mut self,
        layers: Vec<EntityId>,
        warp: Option<TextWarp>,
    ) -> Result<Commit> {
        let encoded = match &warp {
            Some(warp) => {
                warp.validate()?;
                // A mesh on the even grid changes nothing, so it is stored as no warp.
                (!warp.is_identity()).then(|| warp.encode())
            }
            None => None,
        };
        let snapshot = self.snapshot();
        let mut targets = Vec::with_capacity(layers.len());
        for layer in layers {
            Self::text_content(&snapshot, layer)?;
            let typography = snapshot.component::<SceneTypography>(layer)?;
            if encoded.is_none()
                && typography
                    .as_ref()
                    .is_none_or(|value| !value.extensions.contains_key(TEXT_WARP_EXTENSION))
            {
                // Nothing to straighten.
                continue;
            }
            let typography = typography.unwrap_or_else(|| SceneTypography {
                origin: Origin::User,
                preferred_font: None,
                font_weight: None,
                font_style: None,
                size: None,
                auto_fit: true,
                color: None,
                stroke_color: None,
                stroke_width: None,
                alignment: None,
                writing_mode: None,
                extensions: Default::default(),
            });
            targets.push((layer, typography));
        }
        if targets.is_empty() {
            bail!("no text layer has a warp to remove");
        }
        let patch = snapshot.patch(|edit| {
            for (layer, mut typography) in targets {
                edit.promote_entity_to_user(layer)?;
                // A pipeline's writing direction is only a hint (the inspector shows
                // Auto), but saving makes this typography the user's, which would turn
                // the hint into a choice and flip translated text to vertical.
                if !matches!(typography.origin, Origin::User) {
                    typography.writing_mode = None;
                }
                typography.origin = Origin::User;
                match &encoded {
                    Some(value) => {
                        typography
                            .extensions
                            .insert(TEXT_WARP_EXTENSION.to_owned(), value.clone());
                    }
                    None => {
                        typography.extensions.remove(TEXT_WARP_EXTENSION);
                    }
                }
                edit.set(layer, &typography)?;
            }
            Ok(())
        })?;
        self.commit(patch).await
    }

    /// Cuts a stroke (one [`EraseStroke`] per brush size) out of one text
    /// layer's glyphs and border, or puts it back, leaving the page image and
    /// every other layer alone. One commit, so one undo step; `None` when there
    /// was nothing to restore.
    pub(crate) async fn erase_text(
        &mut self,
        layer: EntityId,
        strokes: Vec<EraseStroke>,
    ) -> Result<Option<Commit>> {
        let snapshot = self.snapshot();
        Self::text_content(&snapshot, layer)?;
        let mut typography = snapshot
            .component::<SceneTypography>(layer)?
            .unwrap_or_else(|| SceneTypography {
                origin: Origin::User,
                preferred_font: None,
                font_weight: None,
                font_style: None,
                size: None,
                auto_fit: true,
                color: None,
                stroke_color: None,
                stroke_width: None,
                alignment: None,
                writing_mode: None,
                extensions: Default::default(),
            });
        let mut erasure = typography
            .extensions
            .get(TEXT_ERASE_EXTENSION)
            .and_then(|value| TextErasure::parse(value))
            .unwrap_or_default();
        let mut changed = false;
        for stroke in strokes {
            changed |= erasure.push(stroke)?;
        }
        if !changed {
            return Ok(None);
        }
        // A pipeline's writing direction is only a hint; see `set_text_warp`.
        if !matches!(typography.origin, Origin::User) {
            typography.writing_mode = None;
        }
        typography.origin = Origin::User;
        typography
            .extensions
            .insert(TEXT_ERASE_EXTENSION.to_owned(), erasure.encode());
        let patch = snapshot.patch(|edit| {
            edit.promote_entity_to_user(layer)?;
            edit.set(layer, &typography)?;
            Ok(())
        })?;
        self.commit(patch).await.map(Some)
    }

    /// Undoes what was done to one text box by hand: the warp, the erasing and
    /// the rotation. An automatically placed box also goes back to auto fit; a
    /// box the user drew keeps its place and size. One undo step, or `None`
    /// when there is nothing to reset.
    pub(crate) async fn reset_text(&mut self, layer: EntityId) -> Result<Option<Commit>> {
        let snapshot = self.snapshot();
        let content = Self::text_content(&snapshot, layer)?;
        let mut layout = snapshot
            .component::<SceneTextLayout>(layer)?
            .context("only text layers can be reset")?;
        let typography =
            snapshot
                .component::<SceneTypography>(layer)?
                .and_then(|mut typography| {
                    let warped = typography.extensions.remove(TEXT_WARP_EXTENSION).is_some();
                    let erased = typography.extensions.remove(TEXT_ERASE_EXTENSION).is_some();
                    (warped || erased).then(|| {
                        // See `set_text_warp`.
                        if !matches!(typography.origin, Origin::User) {
                            typography.writing_mode = None;
                        }
                        typography.origin = Origin::User;
                        typography
                    })
                });
        let geometry = snapshot.component::<SceneGeometry>(layer)?;
        let automatic = snapshot.text_layer(layer)?.automatic_target()?.is_some();
        // `Some(None)` removes the geometry; `Some(Some(_))` replaces it.
        let placement = match geometry {
            Some(_) if automatic => Some(None),
            Some(geometry) => {
                let angle = layout.angle_degrees.map_or_else(
                    || match geometry.points.as_slice() {
                        [left, right, _, _] => {
                            (right.y - left.y).atan2(right.x - left.x).to_degrees()
                        }
                        _ => 0.0,
                    },
                    f64::from,
                );
                (angle.abs() > 0.01)
                    .then(|| geometry.upright(angle))
                    .flatten()
                    .map(Some)
            }
            None => None,
        };
        if typography.is_none() && placement.is_none() {
            return Ok(None);
        }
        let patch = snapshot.patch(|edit| {
            edit.promote_entity_to_user(layer)?;
            if let Some(typography) = &typography {
                edit.set(layer, typography)?;
            }
            if let Some(placement) = &placement {
                edit.promote_entity_to_user(content)?;
                layout.origin = Origin::User;
                layout.angle_degrees = None;
                edit.set(layer, &layout)?;
                match placement {
                    Some(geometry) => edit.set(layer, geometry)?,
                    None => edit.remove::<SceneGeometry>(layer)?,
                }
            }
            Ok(())
        })?;
        self.commit(patch).await.map(Some)
    }

    pub(crate) async fn set_geometry(&mut self, updates: Vec<GeometryUpdate>) -> Result<Commit> {
        let snapshot = self.snapshot();
        let updates = updates
            .into_iter()
            .map(|update| {
                let layout = snapshot
                    .component::<SceneTextLayout>(update.layer)?
                    .context("only text layers can change geometry")?;
                let content = Self::text_content(&snapshot, update.layer)?;
                if update.points.is_none()
                    && snapshot
                        .text_layer(update.layer)?
                        .automatic_target()?
                        .is_none()
                {
                    bail!("only automatically placed text can reset its geometry");
                }
                Ok((update, content, layout))
            })
            .collect::<Result<Vec<_>>>()?;
        let patch = snapshot.patch(|edit| {
            for (update, content, mut layout) in updates {
                edit.promote_entity_to_user(update.layer)?;
                edit.promote_entity_to_user(content)?;
                layout.origin = Origin::User;
                layout.angle_degrees = None;
                edit.set(update.layer, &layout)?;
                match update.points {
                    Some(points) => edit.set(
                        update.layer,
                        &SceneGeometry {
                            origin: Origin::User,
                            points: points
                                .into_iter()
                                .map(|point| ScenePoint {
                                    x: point.x,
                                    y: point.y,
                                })
                                .collect(),
                        },
                    )?,
                    None => edit.remove::<SceneGeometry>(update.layer)?,
                }
            }
            Ok(())
        })?;
        self.commit(patch).await
    }

    /// Shows, hides or fades layers. It is not an edit: nothing undoes it.
    pub(crate) async fn set_visibility(
        &mut self,
        layers: Vec<EntityId>,
        visible: Option<bool>,
        opacity: Option<f32>,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let patch = snapshot.patch(|edit| {
            for layer in layers {
                let mut value =
                    snapshot
                        .component::<SceneVisibility>(layer)?
                        .unwrap_or(SceneVisibility {
                            origin: Origin::User,
                            visible: true,
                            opacity: 1.0,
                        });
                if let Some(visible) = visible {
                    value.visible = visible;
                }
                if let Some(opacity) = opacity {
                    value.opacity = opacity;
                }
                value.origin = Origin::User;
                edit.set(layer, &value)?;
            }
            Ok(())
        })?;
        Ok(self.session.commit_unrecorded(patch).await?)
    }

    pub(crate) async fn delete_layers(&mut self, layers: Vec<EntityId>) -> Result<Commit> {
        let snapshot = self.snapshot();
        let layers = Self::unique_roots(&snapshot, layers)?;
        // Deleting the text group takes its text layers with it, so their
        // content entities can be orphaned too.
        let mut holders = layers.clone();
        for layer in &layers {
            if snapshot.component::<SceneTextGroup>(*layer)?.is_some() {
                holders.extend(snapshot.children(*layer)?);
            }
        }
        holders.sort_unstable();
        holders.dedup();
        let mut orphaned_contents = Vec::new();
        for layer in &holders {
            let Some(relation) = snapshot.relation_from::<Presents>(*layer)? else {
                continue;
            };
            let content = relation.value().target;
            if snapshot.relations_to_as::<Presents>(content).count() == 1 {
                orphaned_contents.push(content);
            }
        }
        // A text region whose only text is going away is a leftover of detection
        // that nothing refers to; it would otherwise make the next detection run
        // believe the page was already detected.
        let mut orphaned_regions = Vec::new();
        for content in &orphaned_contents {
            for relation in snapshot.relations_from_as::<RecognizedFrom>(*content) {
                let region = relation.value().target;
                let is_text_region = snapshot
                    .component::<SceneRegion>(region)?
                    .is_some_and(|value| value.kind == TextRegion::kind());
                let kept = snapshot
                    .relations_to_as::<RecognizedFrom>(region)
                    .any(|other| !orphaned_contents.contains(&other.value().source));
                if is_text_region && !kept {
                    orphaned_regions.push(region);
                }
            }
        }
        orphaned_regions.sort_unstable();
        orphaned_regions.dedup();
        // What was cleaned for text that goes away goes with it.
        let lettering = LetteringRemoval::plan(&snapshot, &orphaned_regions, &layers).await?;
        let patch = snapshot.patch(|edit| {
            for layer in layers {
                if snapshot.page(layer).is_ok() {
                    return Err(koharu_scene::Error::Invalid(
                        "delete pages with delete_pages".to_owned(),
                    ));
                }
                edit.remove_entity(layer, RemovePolicy::Cascade)?;
            }
            for content in orphaned_contents {
                if snapshot.entity(content).is_ok() {
                    edit.remove_entity(content, RemovePolicy::Cascade)?;
                }
            }
            for region in orphaned_regions {
                if snapshot.entity(region).is_ok() {
                    edit.remove_entity(region, RemovePolicy::Cascade)?;
                }
            }
            lettering.apply(edit)
        })?;
        self.commit(patch).await
    }

    #[tracing::instrument(level = "info", skip_all, fields(layer = %layer, parent = %parent))]
    pub(crate) async fn move_layer(
        &mut self,
        layer: EntityId,
        parent: EntityId,
        index: usize,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let siblings = snapshot
            .children(parent)?
            .map(|candidate| Ok(Self::is_layer(&snapshot, candidate)?.then_some(candidate)))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let at = Self::placement(&siblings, layer, index);
        let patch = snapshot.patch(|edit| {
            edit.promote_entity_to_user(layer)?;
            if snapshot.component::<SceneTextGroup>(parent)?.is_some() {
                edit.promote_entity_to_user(parent)?;
            }
            edit.move_entity(layer, Some(parent), at)
        })?;
        self.commit(patch).await
    }

    pub(crate) async fn set_geometries(
        &mut self,
        geometries: impl IntoIterator<Item = (EntityId, SceneGeometry, f32)>,
    ) -> Result<Commit> {
        let snapshot = self.snapshot();
        let geometries = geometries
            .into_iter()
            .map(|(element, geometry, angle_degrees)| {
                let mut layout = snapshot
                    .component::<SceneTextLayout>(element)?
                    .context("only text layers can change geometry")?;
                layout.origin = Origin::User;
                layout.angle_degrees = Some(angle_degrees);
                let content = Self::text_content(&snapshot, element)?;
                // Point text ignores its frame when rendering: without an
                // explicit size it draws at the default size, so a frame
                // resize would snap back at the post-commit re-render. Fold
                // the resize ratio into an explicit size instead. Paragraph
                // text re-fits from the frame and keeps its stored intent.
                let resized_typography = (layout.kind == TextLayoutKind::Point)
                    .then(|| -> Option<SceneTypography> {
                        let stored = snapshot.component::<SceneTypography>(element).ok()??;
                        let previous = snapshot.component::<SceneGeometry>(element).ok()??;
                        let scale = point_text_resize_scale(&previous.points, &geometry.points)?;
                        let size = stored.size.unwrap_or(POINT_TEXT_DEFAULT_FONT_SIZE);
                        let mut resized = stored;
                        resized.origin = Origin::User;
                        // Keep the stored auto_fit intent so the inspector
                        // still shows "Auto" exactly like a resized text box;
                        // point text renders from the explicit size either way.
                        resized.size = Some(((size * scale).clamp(0.5, 300.0) * 2.0).round() / 2.0);
                        Some(resized)
                    })
                    .flatten();
                Ok((element, geometry, content, layout, resized_typography))
            })
            .collect::<Result<Vec<_>>>()?;
        let patch = snapshot.patch(|edit| {
            for (element, mut geometry, content, layout, resized_typography) in geometries {
                edit.promote_entity_to_user(element)?;
                edit.promote_entity_to_user(content)?;
                geometry.origin = Origin::User;
                edit.set(element, &geometry)?;
                edit.set(element, &layout)?;
                if let Some(typography) = resized_typography {
                    edit.set(element, &typography)?;
                }
            }
            Ok(())
        })?;
        self.commit(patch).await
    }

    pub(crate) async fn apply_raster_stroke(
        &mut self,
        page: EntityId,
        layer: Option<EntityId>,
        mode: RasterStrokeMode,
        color: [u8; 4],
        points: Vec<BrushPoint>,
        images: &Renderer,
    ) -> Result<(Commit, EntityId)> {
        check_stroke(&points, "a raster stroke")?;
        if layer.is_none() && mode == RasterStrokeMode::Erase {
            bail!("eraser requires a raster layer target");
        }
        self.edit_raster(page, layer, images, move |image| {
            rasterize_stroke(image, mode, color, &points);
        })
        .await
    }

    /// Changes the pixels of `layer`, or of the page's cleanup layer (made if
    /// absent) when `layer` is `None`, as one user edit.
    pub(crate) async fn edit_raster(
        &mut self,
        page: EntityId,
        layer: Option<EntityId>,
        images: &Renderer,
        paint: impl FnOnce(&mut RgbaImage) + Send + 'static,
    ) -> Result<(Commit, EntityId)> {
        let snapshot = self.snapshot();
        let page_value = snapshot.page(page)?.page()?;
        let width = page_value.width.round() as u32;
        let height = page_value.height.round() as u32;
        if width == 0 || height == 0 {
            bail!("page dimensions must be positive");
        }
        let mut target = layer;
        if target.is_none() {
            // Brush strokes merge into the page's cleanup layer so that
            // touch-ups never scatter across per-stroke paint layers.
            target = snapshot.children(page)?.find(|entity| {
                snapshot
                    .component::<SceneRasterLayer>(*entity)
                    .ok()
                    .flatten()
                    .is_some_and(|layer| layer.kind == RasterLayerKind::Cleanup)
            });
        }
        let mut raster_layer = None;
        let mut promote_layer = false;
        // The layer's pixels as the renderer still holds them, or its file.
        let mut decoded = None;
        let mut encoded = None;
        if let Some(layer) = target {
            if snapshot.parent(layer)? != Some(page) {
                bail!("the raster target must be a layer on the active page");
            }
            let target = snapshot
                .component::<SceneRasterLayer>(layer)?
                .context("the raster target must be a layer on the active page")?;
            promote_layer = target.origin != Origin::User
                || snapshot
                    .component::<EntityOrigin>(layer)?
                    .is_some_and(|origin| origin.origin != Origin::User);
            raster_layer = Some(target);
            if let Some(asset) = snapshot.asset(layer, &AssetRole::new("source")?)? {
                // The renderer usually still holds the layer the last stroke wrote.
                decoded = images.decoded_pixels(asset.blob);
                if decoded.is_none() {
                    encoded = Some(snapshot.read_blob(asset.blob).await?);
                }
            }
        }
        // Whole-page work, so off the async runtime, which serves the canvas.
        let (bytes, pixels) = tokio_rayon::spawn(move || -> Result<(Arc<[u8]>, Vec<u8>)> {
            let mut image = match (decoded, encoded) {
                (Some((width, height, pixels)), _) => {
                    RgbaImage::from_raw(width, height, pixels.to_vec())
                        .context("decoded raster pixels don't match their size")?
                }
                (None, Some(bytes)) => image::load_from_memory(&bytes)?.to_rgba8(),
                (None, None) => RgbaImage::new(width, height),
            };
            if image.dimensions() != (width, height) {
                bail!("raster layer dimensions must match the page");
            }
            paint(&mut image);
            let mut bytes = Cursor::new(Vec::new());
            let image = DynamicImage::ImageRgba8(image);
            image.write_to(&mut bytes, ImageFormat::Png)?;
            Ok((bytes.into_inner().into(), image.into_rgba8().into_raw()))
        })
        .await?;
        let source = AssetRole::new("source")?;
        let mut committed_layer = target;
        let patch = snapshot.patch(|edit| {
            let layer = if let Some(layer) = committed_layer {
                if promote_layer {
                    edit.promote_entity_to_user(layer)?;
                    let raster = raster_layer
                        .as_mut()
                        .expect("an existing raster target has a layer component");
                    raster.origin = Origin::User;
                    edit.set(layer, raster)?;
                }
                layer
            } else {
                let at = snapshot
                    .page(page)?
                    .text_group()?
                    .map_or(At::End, |group| At::Before(group.id()));
                let layer = edit.add_entity(page, at)?;
                edit.set(
                    layer,
                    &SceneRasterLayer {
                        origin: Origin::User,
                        name: "Cleanup".to_string(),
                        kind: RasterLayerKind::Cleanup,
                    },
                )?;
                committed_layer = Some(layer);
                layer
            };
            edit.set_asset(
                layer,
                &source,
                AssetInput::new(
                    Arc::clone(&bytes),
                    "image/png",
                    AssetMetadata {
                        width: Some(width),
                        height: Some(height),
                        attributes: Default::default(),
                    },
                ),
            )
        })?;
        let commit = self.commit(patch).await?;
        let layer =
            committed_layer.expect("raster layer was selected or added while building the patch");
        if let Some(asset) = commit.snapshot.asset(layer, &source)? {
            images.keep_decoded(asset.blob, width, height, bytes, pixels);
        }
        Ok((commit, layer))
    }

    /// `None` when there is nothing left to undo: pressing the key again is not an error.
    pub(crate) async fn undo(&mut self) -> Result<Option<Commit>> {
        let Some(revisions) = self.undo.pop() else {
            return Ok(None);
        };
        let commit = match self.session.undo_many(revisions.iter().copied()).await {
            Ok(commit) => commit,
            Err(error) => {
                self.undo.push(revisions);
                return Err(error.into());
            }
        };
        self.redo.push(vec![commit.revision]);
        self.forget_trimmed_steps();
        Ok(Some(commit))
    }

    pub(crate) async fn redo(&mut self) -> Result<Option<Commit>> {
        let Some(revisions) = self.redo.pop() else {
            return Ok(None);
        };
        let commit = match self.session.undo_many(revisions.iter().copied()).await {
            Ok(commit) => commit,
            Err(error) => {
                self.redo.push(revisions);
                return Err(error.into());
            }
        };
        self.undo.push(vec![commit.revision]);
        self.forget_trimmed_steps();
        Ok(Some(commit))
    }

    /// Drops the undo and redo steps that reach back past what the session
    /// still keeps. The session caps its history, and asking it to undo a
    /// revision it dropped is an error.
    fn forget_trimmed_steps(&mut self) {
        let oldest = self.session.oldest_undoable();
        let restorable = |steps: &Vec<Revision>| {
            oldest.is_some_and(|oldest| steps.iter().all(|revision| *revision >= oldest))
        };
        self.undo.retain(restorable);
        self.redo.retain(restorable);
    }

    pub(crate) fn record(&mut self, revisions: Vec<Revision>) {
        if !revisions.is_empty() {
            self.undo.push(revisions);
            self.redo.clear();
        }
    }

    pub(crate) fn record_commit(&mut self, commit: &Commit) {
        if commit.changes.to != commit.changes.from {
            self.record(vec![commit.revision]);
        }
    }

    /// Adds a commit to the undo step that holds `first`, so that everything one action
    /// did comes back at once. Edits made while the action ran keep their own steps.
    pub(crate) fn record_into(&mut self, first: Revision, commit: &Commit) {
        if commit.changes.to == commit.changes.from {
            return;
        }
        match self.undo.iter_mut().find(|step| step.contains(&first)) {
            Some(step) => {
                step.push(commit.revision);
                self.redo.clear();
            }
            None => self.record(vec![commit.revision]),
        }
    }

    pub(crate) async fn commit_rebased(
        &mut self,
        patch: koharu_scene::Patch,
    ) -> Result<Option<Commit>> {
        let current = self.snapshot();
        let patch = match patch.rebase_on(&current) {
            Ok(patch) => patch,
            Err(
                error @ (koharu_scene::Error::PatchConflict(_)
                | koharu_scene::Error::EntityNotFound(_)
                | koharu_scene::Error::RelationNotFound(_)),
            ) => {
                tracing::debug!(%error, "pipeline output was superseded by a document edit");
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        if patch.is_empty() {
            return Ok(None);
        }
        Ok(Some(self.commit(patch).await?))
    }

    async fn commit(&mut self, patch: koharu_scene::Patch) -> Result<Commit> {
        let commit = self.session.commit(patch).await?;
        self.forget_trimmed_steps();
        Ok(commit)
    }

    pub(crate) fn page(snapshot: &Snapshot, page: EntityId) -> Result<Page> {
        let value = snapshot.page(page)?.page()?;
        let source = Self::asset_id(snapshot, page, "source")?;
        let mut layers = Vec::new();
        Self::collect_layer_views(snapshot, page, &mut layers)?;
        if let Some(image) = source.clone() {
            layers.insert(
                0,
                Layer::Artwork {
                    id: page,
                    parent: None,
                    geometry: Geometry {
                        points: vec![
                            Point { x: 0.0, y: 0.0 },
                            Point {
                                x: value.width,
                                y: 0.0,
                            },
                            Point {
                                x: value.width,
                                y: value.height,
                            },
                            Point {
                                x: 0.0,
                                y: value.height,
                            },
                        ],
                    },
                    visibility: LayerVisibility {
                        visible: true,
                        opacity: 1.0,
                    },
                    image,
                },
            );
        }
        Ok(Page {
            id: page,
            label: value.label,
            size: PageSize {
                width: value.width,
                height: value.height,
            },
            layers,
        })
    }

    fn layer_view(snapshot: &Snapshot, layer: EntityId) -> Result<Layer> {
        let parent = snapshot.parent(layer)?;
        let visibility = Self::layer_visibility(snapshot, layer)?;
        if let Some(group) = snapshot.component::<SceneGroup>(layer)? {
            return Ok(Layer::Group {
                id: layer,
                parent,
                visibility,
                name: group.name,
                role: snapshot
                    .component::<SceneTextGroup>(layer)?
                    .map(|_| GroupRole::Text),
            });
        }
        if let Some(layout) = snapshot.component::<SceneTextLayout>(layer)? {
            let text_layer = snapshot.text_layer(layer)?;
            let content = text_layer.content()?;
            let source = content.source()?.map(|source| SourceText {
                text: source.text.value,
                language: source.language.map(|language| language.to_string()),
            });
            let translation = content.translation()?.map(|translation| Translation {
                text: translation.text.value,
                language: translation.language.map(|language| language.to_string()),
            });
            let role = content.role()?.map(|role| role.role);
            let source_region = content.source_region()?.map(|region| region.id());
            let automatic_region = text_layer.automatic_target()?.map(|region| region.id());
            let typography = text_layer.typography()?.map(Self::typography_view);
            return Ok(Layer::Text {
                id: layer,
                parent,
                geometry: snapshot
                    .component::<SceneGeometry>(layer)?
                    .map(Self::geometry_view),
                angle_degrees: layout.angle_degrees,
                visibility,
                content: Box::new(TextContent {
                    id: content.id(),
                    source,
                    translation,
                    role,
                    source_region,
                }),
                typography,
                layout: layout.kind,
                automatic_region,
            });
        }
        if let Some(raster) = snapshot.component::<SceneRasterLayer>(layer)? {
            return Ok(Layer::Raster {
                id: layer,
                parent,
                visibility,
                image: Self::asset_id(snapshot, layer, "source")?,
                name: raster.name,
                kind: raster.kind,
            });
        }
        let geometry = snapshot
            .component::<SceneGeometry>(layer)?
            .map(Self::geometry_view)
            .context("image layer has no geometry")?;
        let image = Self::asset_id(snapshot, layer, "source")?
            .context("image layer has no source asset")?;
        Ok(Layer::Image {
            id: layer,
            parent,
            geometry,
            visibility,
            image,
        })
    }

    fn layer_visibility(snapshot: &Snapshot, layer: EntityId) -> Result<LayerVisibility> {
        Ok(snapshot.component::<SceneVisibility>(layer)?.map_or(
            LayerVisibility {
                visible: true,
                opacity: 1.0,
            },
            |visibility| LayerVisibility {
                visible: visibility.visible,
                opacity: visibility.opacity,
            },
        ))
    }

    fn typography_view(typography: SceneTypography) -> Typography {
        let tracking = typography.tracking();
        let writing_mode = if matches!(&typography.origin, Origin::User) {
            typography.writing_mode
        } else {
            None
        };
        Typography {
            preferred_font: typography.preferred_font,
            font_weight: typography.font_weight,
            font_style: typography.font_style,
            size: typography.size,
            auto_fit: typography.auto_fit,
            color: typography.color,
            stroke_color: typography.stroke_color,
            stroke_width: typography.stroke_width,
            alignment: typography.alignment,
            writing_mode,
            tracking,
            fill_image: typography
                .extensions
                .get(TEXT_FILL_EXTENSION)
                .is_some_and(|value| value.starts_with("image")),
            stroke_image: typography
                .extensions
                .get(TEXT_STROKE_FILL_EXTENSION)
                .is_some_and(|value| value.starts_with("image")),
            warp: typography
                .extensions
                .get(TEXT_WARP_EXTENSION)
                .and_then(|value| TextWarp::parse(value)),
            erased: typography.extensions.contains_key(TEXT_ERASE_EXTENSION),
        }
    }

    fn geometry_view(geometry: SceneGeometry) -> Geometry {
        Geometry {
            points: geometry
                .points
                .into_iter()
                .map(|point| Point {
                    x: point.x,
                    y: point.y,
                })
                .collect(),
        }
    }

    fn asset_id(snapshot: &Snapshot, entity: EntityId, role: &str) -> Result<Option<String>> {
        Ok(snapshot
            .asset(entity, &AssetRole::new(role)?)?
            .map(|asset| asset.blob.to_string()))
    }

    fn is_layer(snapshot: &Snapshot, entity: EntityId) -> Result<bool> {
        Ok(snapshot.component::<SceneGroup>(entity)?.is_some()
            || snapshot.component::<SceneTextLayout>(entity)?.is_some()
            || snapshot.component::<SceneRasterLayer>(entity)?.is_some()
            || (snapshot.component::<SceneGeometry>(entity)?.is_some()
                && snapshot
                    .asset(entity, &AssetRole::new("source")?)?
                    .is_some()))
    }

    fn is_content_layer(snapshot: &Snapshot, entity: EntityId) -> Result<bool> {
        Ok(
            snapshot.component::<SceneGroup>(entity)?.is_none()
                && Self::is_layer(snapshot, entity)?,
        )
    }

    fn collect_layer_views(
        snapshot: &Snapshot,
        parent: EntityId,
        layers: &mut Vec<Layer>,
    ) -> Result<()> {
        for child in snapshot.children(parent)? {
            if !Self::is_layer(snapshot, child)? {
                continue;
            }
            let group = snapshot.component::<SceneGroup>(child)?.is_some();
            layers.push(Self::layer_view(snapshot, child)?);
            if group {
                Self::collect_layer_views(snapshot, child, layers)?;
            }
        }
        Ok(())
    }

    fn text_content(snapshot: &Snapshot, layer: EntityId) -> Result<EntityId> {
        snapshot
            .text_layer(layer)?
            .content()
            .map(|content| content.id())
            .map_err(Into::into)
    }

    fn placement(siblings: &[EntityId], moving: EntityId, index: usize) -> At {
        siblings
            .iter()
            .copied()
            .filter(|entity| *entity != moving)
            .nth(index)
            .map_or(At::End, At::Before)
    }

    fn unique_roots(snapshot: &Snapshot, entities: Vec<EntityId>) -> Result<Vec<EntityId>> {
        let selected = entities.into_iter().collect::<HashSet<_>>();
        let mut roots = Vec::new();
        for entity in selected.iter().copied() {
            let mut parent = snapshot.parent(entity)?;
            let mut nested = false;
            while let Some(value) = parent {
                if selected.contains(&value) {
                    nested = true;
                    break;
                }
                parent = snapshot.parent(value)?;
            }
            if !nested {
                roots.push(entity);
            }
        }
        roots.sort_unstable();
        Ok(roots)
    }

    fn geometry_from_frame(frame: Frame) -> Result<SceneGeometry> {
        if !frame.x.is_finite()
            || !frame.y.is_finite()
            || !frame.width.is_finite()
            || !frame.height.is_finite()
            || !frame.angle_degrees.is_finite()
            || frame.width <= 0.0
            || frame.height <= 0.0
        {
            bail!("frame must contain finite coordinates and positive dimensions");
        }
        let center_x = f64::from(frame.x + frame.width * 0.5);
        let center_y = f64::from(frame.y + frame.height * 0.5);
        let half_width = f64::from(frame.width) * 0.5;
        let half_height = f64::from(frame.height) * 0.5;
        let (sin, cos) = f64::from(frame.angle_degrees).to_radians().sin_cos();
        Ok(SceneGeometry {
            origin: Origin::User,
            points: [
                (-half_width, -half_height),
                (half_width, -half_height),
                (half_width, half_height),
                (-half_width, half_height),
            ]
            .map(|(x, y)| ScenePoint {
                x: center_x + x * cos - y * sin,
                y: center_y + x * sin + y * cos,
            })
            .into(),
        })
    }
}

fn copy_directory(source: &std::path::Path, target: &std::path::Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(source) {
        let entry = entry?;
        let relative = entry.path().strip_prefix(source)?;
        let destination = target.join(relative);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&destination)?;
        } else {
            std::fs::copy(entry.path(), &destination)?;
        }
    }
    Ok(())
}

fn validate_project_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("project name cannot be empty");
    }
    if name.ends_with(['.', ' '])
        || name
            .chars()
            .any(|character| character.is_control() || r#"<>:"/\|?*"#.contains(character))
    {
        bail!("project name contains characters that cannot be used in a file name");
    }
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|number| {
                matches!(number, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
    {
        bail!("project name is reserved by Windows");
    }
    Ok(name.to_owned())
}

fn rasterize_stroke(
    image: &mut RgbaImage,
    mode: RasterStrokeMode,
    color: [u8; 4],
    points: &[BrushPoint],
) {
    // The first point is a dot; every segment has its end point's diameter.
    for (start, end) in points
        .first()
        .map(|point| (point, point))
        .into_iter()
        .chain(points.iter().zip(points.iter().skip(1)))
    {
        let radius = f64::from(end.diameter) * 0.5;
        let left = (start.x.min(end.x) - radius - 0.5).floor().max(0.0) as u32;
        let top = (start.y.min(end.y) - radius - 0.5).floor().max(0.0) as u32;
        let right = (start.x.max(end.x) + radius + 0.5)
            .ceil()
            .min(f64::from(image.width())) as u32;
        let bottom = (start.y.max(end.y) + radius + 0.5)
            .ceil()
            .min(f64::from(image.height())) as u32;
        let dx = end.x - start.x;
        let dy = end.y - start.y;
        let length_squared = dx * dx + dy * dy;
        for y in top..bottom {
            for x in left..right {
                let px = f64::from(x) + 0.5;
                let py = f64::from(y) + 0.5;
                let t = if length_squared == 0.0 {
                    0.0
                } else {
                    (((px - start.x) * dx + (py - start.y) * dy) / length_squared).clamp(0.0, 1.0)
                };
                let distance =
                    ((px - (start.x + t * dx)).powi(2) + (py - (start.y + t * dy)).powi(2)).sqrt();
                let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0) as f32;
                if coverage == 0.0 {
                    continue;
                }
                let pixel = image.get_pixel_mut(x, y);
                match mode {
                    RasterStrokeMode::Paint => {
                        let source_alpha = f32::from(color[3]) / 255.0 * coverage;
                        let destination_alpha = f32::from(pixel[3]) / 255.0;
                        let output_alpha = source_alpha + destination_alpha * (1.0 - source_alpha);
                        if output_alpha > 0.0 {
                            for channel in 0..3 {
                                let source = f32::from(color[channel]) / 255.0;
                                let destination = f32::from(pixel[channel]) / 255.0;
                                pixel[channel] = (((source * source_alpha
                                    + destination * destination_alpha * (1.0 - source_alpha))
                                    / output_alpha)
                                    * 255.0)
                                    .round() as u8;
                            }
                        }
                        pixel[3] = (output_alpha * 255.0).round() as u8;
                    }
                    RasterStrokeMode::Erase => {
                        pixel[3] = (f32::from(pixel[3]) * (1.0 - coverage)).round() as u8;
                    }
                }
            }
        }
    }
}

/// The letter spacing a text layer can have; tighter glyphs would pile on one another.
const TRACKING_MIN: i32 = -300;
const TRACKING_MAX: i32 = 1000;

/// Point text renders at this size when no explicit size is stored; mirrors
/// the renderer's `POINT_DEFAULT_FONT_SIZE`.
const POINT_TEXT_DEFAULT_FONT_SIZE: f32 = 24.0;

/// A relative edge change below this is float noise from moves and pure
/// rotations, not a resize.
const POINT_TEXT_RESIZE_EPSILON: f32 = 0.005;

/// The relative scale between two four-corner quads: the larger ratio of the
/// width and height edges. Edge lengths are rotation-invariant, so moving or
/// rotating a layer never yields a scale; non-quad geometry returns none.
fn point_text_resize_scale(previous: &[ScenePoint], next: &[ScenePoint]) -> Option<f32> {
    if previous.len() != 4 || next.len() != 4 {
        return None;
    }
    let edge = |points: &[ScenePoint], from: usize, to: usize| -> f64 {
        let dx = points[to].x - points[from].x;
        let dy = points[to].y - points[from].y;
        (dx * dx + dy * dy).sqrt()
    };
    let ratio = |from: usize, to: usize| -> Option<f32> {
        let before = edge(previous, from, to);
        (before > f64::EPSILON).then(|| (edge(next, from, to) / before) as f32)
    };
    let scale = ratio(0, 1)?.max(ratio(1, 2)?);
    (scale.is_finite() && (scale - 1.0).abs() > POINT_TEXT_RESIZE_EPSILON).then_some(scale)
}

#[cfg(test)]
mod tests {
    #[test]
    fn project_files_rename_and_duplicate() {
        let directory = tempfile::tempdir().unwrap();
        let library = ProjectLibrary {
            root: directory.path().to_owned(),
        };
        std::fs::write(directory.path().join("A.khr"), b"data").unwrap();

        assert_eq!(library.duplicate("A").unwrap(), "A copy");
        assert_eq!(library.duplicate("A").unwrap(), "A copy 2");
        assert_eq!(
            std::fs::read(directory.path().join("A copy.khr")).unwrap(),
            b"data"
        );

        library.rename("A", "B").unwrap();
        assert!(!directory.path().join("A.khr").exists());
        assert!(directory.path().join("B.khr").exists());
        assert!(library.rename("B", "A copy").is_err());
        assert!(library.rename("B", "bad/name").is_err());
        assert!(library.rename("missing", "other").is_err());
    }

    #[tokio::test]
    async fn names_that_could_never_open_are_refused() {
        let directory = tempfile::tempdir().unwrap();
        let library = ProjectLibrary {
            root: directory.path().to_owned(),
        };
        let long = "a".repeat(250);
        std::fs::write(directory.path().join("A.khr"), b"data").unwrap();

        assert!(library.create(&long).await.is_err());
        assert!(library.rename("A", &long).is_err());
        assert_eq!(library.list().unwrap().len(), 1);
        let taken = library.create("a").await.err().unwrap();
        assert!(taken.to_string().contains("already exists"));

        // The longest name allowed is one SQLite can really open.
        let refusal = library.create(&long).await.err().unwrap().to_string();
        let limit: usize = refusal
            .split_whitespace()
            .find_map(|word| word.parse().ok())
            .unwrap();
        library.create(&"b".repeat(limit)).await.unwrap();
        assert!(library.create(&"c".repeat(limit + 1)).await.is_err());
    }

    #[test]
    fn legacy_project_folders_rename_and_duplicate() {
        let directory = tempfile::tempdir().unwrap();
        let library = ProjectLibrary {
            root: directory.path().to_owned(),
        };
        let folder = directory.path().join("L.khrproj");
        std::fs::create_dir_all(folder.join("pages")).unwrap();
        std::fs::write(folder.join("pages/file"), b"x").unwrap();

        assert_eq!(library.duplicate("L").unwrap(), "L copy");
        assert!(directory.path().join("L copy.khrproj/pages/file").exists());
        library.rename("L", "M").unwrap();
        assert!(directory.path().join("M.khrproj/pages/file").exists());
    }

    use koharu_scene::{Generation, ProducerId, WritingMode};

    use super::*;

    #[tokio::test]
    async fn set_typography_coerces_a_sizeless_manual_intent_to_auto_fit() {
        let mut session = Session::memory().await.unwrap();
        let mut setup = session.snapshot().edit();
        let page = setup
            .add_page(PageDraft::new("page", 500.0, 500.0), At::End)
            .unwrap();
        session.commit(setup.finish().unwrap()).await.unwrap();
        let mut project = Project::new(session, "test".to_owned());

        let (_, layer) = project
            .add_text(
                page,
                Frame {
                    x: 10.0,
                    y: 10.0,
                    width: 100.0,
                    height: 50.0,
                    angle_degrees: 0.0,
                },
                TextLayoutKind::Paragraph,
            )
            .await
            .unwrap();

        // The combination the scene rejects: manual sizing without a size.
        let commit = project
            .set_typography(vec![TypographyUpdate {
                layer,
                typography: Typography {
                    preferred_font: Some("Comix".to_owned()),
                    font_weight: Some(5),
                    font_style: None,
                    size: None,
                    auto_fit: false,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: None,
                    tracking: 0,
                    fill_image: false,
                    stroke_image: false,
                    warp: None,
                    erased: false,
                },
            }])
            .await
            .expect("a sizeless manual intent must coerce to auto fit");

        let stored = commit
            .snapshot
            .component::<SceneTypography>(layer)
            .unwrap()
            .expect("the layer keeps typography");
        assert!(stored.auto_fit);
        assert_eq!(stored.size, None);
        assert_eq!(stored.preferred_font.as_deref(), Some("Comix"));

        // Out-of-range weights drop to the font default instead of failing.
        let commit = project
            .set_typography(vec![TypographyUpdate {
                layer,
                typography: Typography {
                    preferred_font: None,
                    font_weight: Some(0),
                    font_style: None,
                    size: Some(24.0),
                    auto_fit: false,
                    color: None,
                    stroke_color: None,
                    stroke_width: None,
                    alignment: None,
                    writing_mode: None,
                    tracking: 0,
                    fill_image: false,
                    stroke_image: false,
                    warp: None,
                    erased: false,
                },
            }])
            .await
            .unwrap();
        let stored = commit
            .snapshot
            .component::<SceneTypography>(layer)
            .unwrap()
            .expect("the layer keeps typography");
        assert_eq!(stored.font_weight, None);
        assert_eq!(stored.size, Some(24.0));
        assert!(!stored.auto_fit);
    }

    #[tokio::test]
    async fn set_geometries_scales_point_text_with_the_frame_but_not_paragraph_text() {
        let mut session = Session::memory().await.unwrap();
        let mut setup = session.snapshot().edit();
        let page = setup
            .add_page(PageDraft::new("page", 500.0, 500.0), At::End)
            .unwrap();
        session.commit(setup.finish().unwrap()).await.unwrap();
        let mut project = Project::new(session, "test".to_owned());

        let (_, point) = project
            .add_text(
                page,
                Frame {
                    x: 10.0,
                    y: 10.0,
                    width: 100.0,
                    height: 50.0,
                    angle_degrees: 0.0,
                },
                TextLayoutKind::Point,
            )
            .await
            .unwrap();
        let (_, paragraph) = project
            .add_text(
                page,
                Frame {
                    x: 10.0,
                    y: 80.0,
                    width: 100.0,
                    height: 50.0,
                    angle_degrees: 0.0,
                },
                TextLayoutKind::Paragraph,
            )
            .await
            .unwrap();

        // Doubling a point-text frame doubles its glyphs; paragraph text
        // keeps its intent and re-fits from the frame instead.
        let commit = project
            .set_geometries([
                (
                    point,
                    Project::geometry_from_frame(Frame {
                        x: 10.0,
                        y: 10.0,
                        width: 200.0,
                        height: 100.0,
                        angle_degrees: 0.0,
                    })
                    .unwrap(),
                    0.0,
                ),
                (
                    paragraph,
                    Project::geometry_from_frame(Frame {
                        x: 10.0,
                        y: 80.0,
                        width: 200.0,
                        height: 100.0,
                        angle_degrees: 0.0,
                    })
                    .unwrap(),
                    0.0,
                ),
            ])
            .await
            .unwrap();
        let point_typography = commit
            .snapshot
            .component::<SceneTypography>(point)
            .unwrap()
            .expect("point text keeps typography");
        assert_eq!(point_typography.size, Some(48.0));
        // The auto-fit intent is kept: the inspector keeps showing "Auto",
        // while the stored size drives point text rendering.
        assert!(point_typography.auto_fit);
        assert_eq!(point_typography.origin, Origin::User);
        let paragraph_typography = commit
            .snapshot
            .component::<SceneTypography>(paragraph)
            .unwrap()
            .expect("paragraph text keeps typography");
        assert_eq!(paragraph_typography.size, None);

        // Rotating the point-text frame preserves edge lengths: no rescale.
        let commit = project
            .set_geometries([(
                point,
                Project::geometry_from_frame(Frame {
                    x: 10.0,
                    y: 10.0,
                    width: 200.0,
                    height: 100.0,
                    angle_degrees: 90.0,
                })
                .unwrap(),
                90.0,
            )])
            .await
            .unwrap();
        let point_typography = commit
            .snapshot
            .component::<SceneTypography>(point)
            .unwrap()
            .expect("point text keeps typography");
        assert_eq!(point_typography.size, Some(48.0));
    }

    #[test]
    fn only_user_authored_direction_is_projected_as_an_override() {
        let mut typography = SceneTypography {
            origin: Origin::Generated(Generation::new(
                ProducerId::new("dev.koharu.pipeline.detection").expect("valid producer"),
            )),
            preferred_font: None,
            font_weight: None,
            font_style: None,
            size: None,
            auto_fit: true,
            color: None,
            stroke_color: None,
            stroke_width: None,
            alignment: None,
            writing_mode: Some(WritingMode::Vertical),
            extensions: Default::default(),
        };

        assert_eq!(
            Project::typography_view(typography.clone()).writing_mode,
            None
        );
        typography.origin = Origin::User;
        assert_eq!(
            Project::typography_view(typography).writing_mode,
            Some(WritingMode::Vertical)
        );
    }

    #[tokio::test]
    async fn pipeline_commit_rebases_or_yields_to_the_manual_edit() {
        let mut session = Session::memory().await.unwrap();
        let mut setup = session.snapshot().edit();
        let pipeline_page = setup
            .add_page(PageDraft::new("pipeline", 100.0, 100.0), At::End)
            .unwrap();
        let manual_page = setup
            .add_page(PageDraft::new("manual", 100.0, 100.0), At::End)
            .unwrap();
        session.commit(setup.finish().unwrap()).await.unwrap();
        let mut project = Project::new(session, "test".to_owned());

        let base = project.snapshot();
        let pipeline = base
            .patch(|edit| {
                edit.set_page(
                    pipeline_page,
                    PageDraft::new("pipeline result", 100.0, 100.0),
                )
            })
            .unwrap();
        let manual = base
            .patch(|edit| edit.set_page(manual_page, PageDraft::new("manual edit", 100.0, 100.0)))
            .unwrap();
        project.commit(manual).await.unwrap();

        let commit = project.commit_rebased(pipeline).await.unwrap().unwrap();
        assert_eq!(
            commit
                .snapshot
                .page(pipeline_page)
                .unwrap()
                .page()
                .unwrap()
                .label,
            "pipeline result"
        );
        assert_eq!(
            commit
                .snapshot
                .page(manual_page)
                .unwrap()
                .page()
                .unwrap()
                .label,
            "manual edit"
        );

        let base = project.snapshot();
        let pipeline = base
            .patch(|edit| {
                edit.set_page(
                    pipeline_page,
                    PageDraft::new("stale pipeline", 100.0, 100.0),
                )
            })
            .unwrap();
        let manual = base
            .patch(|edit| {
                edit.set_page(pipeline_page, PageDraft::new("latest manual", 100.0, 100.0))
            })
            .unwrap();
        project.commit(manual).await.unwrap();

        assert!(project.commit_rebased(pipeline).await.unwrap().is_none());
        assert_eq!(
            project
                .snapshot()
                .page(pipeline_page)
                .unwrap()
                .page()
                .unwrap()
                .label,
            "latest manual"
        );
    }

    #[tokio::test]
    async fn commits_of_one_action_are_one_undo_step() {
        let directory = tempfile::tempdir().unwrap();
        let mut project = Project::create("test".into(), directory.path().join("test.khr"))
            .await
            .unwrap();
        let frame = |x| Frame {
            x,
            y: 10.0,
            width: 20.0,
            height: 20.0,
            angle_degrees: 0.0,
        };
        let patch = project
            .snapshot()
            .patch(|edit| {
                edit.add_page(PageDraft::new("page", 100.0, 100.0), At::End)?;
                Ok(())
            })
            .unwrap();
        project.commit(patch).await.unwrap();
        let page = project.active_page.or_else(|| {
            project.reconcile_page();
            project.active_page
        });
        let page = page.unwrap();

        let (first, box_layer) = project.add_ocr_box(page, frame(10.0)).await.unwrap();
        project.record_commit(&first);
        let (between, typed) = project.add_text_box(page, frame(40.0)).await.unwrap();
        project.record_commit(&between);
        let read = project
            .set_source_text(box_layer, "read".into())
            .await
            .unwrap();
        project.record_into(first.revision, &read);
        assert_eq!(project.undo.len(), 2);

        project.undo().await.unwrap();
        assert!(project.snapshot().entity(typed).is_err());
        assert!(project.snapshot().entity(box_layer).is_ok());
        project.undo().await.unwrap();
        assert!(project.snapshot().entity(box_layer).is_err());

        project.redo().await.unwrap();
        assert!(project.snapshot().entity(box_layer).is_ok());
        assert!(project.snapshot().entity(typed).is_err());
    }

    #[tokio::test]
    async fn deleting_a_read_box_takes_back_its_cleaning() {
        let directory = tempfile::tempdir().unwrap();
        let mut project = Project::create("test".into(), directory.path().join("test.khr"))
            .await
            .unwrap();
        let patch = project
            .snapshot()
            .patch(|edit| {
                edit.add_page(PageDraft::new("page", 100.0, 100.0), At::End)?;
                Ok(())
            })
            .unwrap();
        project.commit(patch).await.unwrap();
        project.reconcile_page();
        let page = project.active_page.unwrap();
        let frame = |x| Frame {
            x,
            y: 10.0,
            width: 20.0,
            height: 20.0,
            angle_degrees: 0.0,
        };
        let (_, wrong) = project.add_ocr_box(page, frame(10.0)).await.unwrap();
        let (_, right) = project.add_ocr_box(page, frame(60.0)).await.unwrap();
        let (_, typed) = project.add_text_box(page, frame(35.0)).await.unwrap();
        let renderer = Renderer::new().unwrap();
        // The cleaning under all three boxes.
        let (_, cleanup) = project
            .edit_raster(page, None, &renderer, |image| {
                for x in [20, 45, 70] {
                    image.put_pixel(x, 20, image::Rgba([255; 4]));
                }
            })
            .await
            .unwrap();
        let alphas = async |project: &Project| {
            let snapshot = project.snapshot();
            let source = AssetRole::new("source").unwrap();
            let asset = snapshot.asset(cleanup, &source).unwrap().unwrap();
            let bytes = snapshot.read_blob(asset.blob).await.unwrap();
            let image = image::load_from_memory(&bytes).unwrap().to_rgba8();
            [20, 45, 70].map(|x| image.get_pixel(x, 20)[3])
        };

        // A hand-drawn box cleaned nothing.
        let commit = project.delete_layers(vec![typed]).await.unwrap();
        project.record_commit(&commit);
        assert_eq!(alphas(&project).await, [255, 255, 255]);

        let commit = project.delete_layers(vec![wrong]).await.unwrap();
        project.record_commit(&commit);
        assert_eq!(alphas(&project).await, [0, 255, 255]);

        project.undo().await.unwrap();
        assert!(project.snapshot().entity(wrong).is_ok());
        assert_eq!(alphas(&project).await, [255, 255, 255]);

        // A cleanup layer left with nothing on it goes, so the page can be
        // cleaned again.
        project
            .edit_raster(page, Some(cleanup), &renderer, |image| {
                image.put_pixel(45, 20, image::Rgba([0; 4]));
            })
            .await
            .unwrap();
        project.delete_layers(vec![wrong, right]).await.unwrap();
        assert!(project.snapshot().entity(cleanup).is_err());
    }

    #[tokio::test]
    async fn hidden_text_is_not_undone_and_shows_again_on_open() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("test.khr");
        let mut project = Project::create("test".into(), path.clone()).await.unwrap();
        let patch = project
            .snapshot()
            .patch(|edit| {
                edit.add_page(PageDraft::new("page", 100.0, 100.0), At::End)?;
                Ok(())
            })
            .unwrap();
        project.commit(patch).await.unwrap();
        project.reconcile_page();
        let page = project.active_page.unwrap();
        let frame = Frame {
            x: 10.0,
            y: 10.0,
            width: 20.0,
            height: 20.0,
            angle_degrees: 0.0,
        };
        let (added, layer) = project.add_text_box(page, frame).await.unwrap();
        project.record_commit(&added);
        let group = project.snapshot().parent(layer).unwrap().unwrap();
        let visible = |project: &Project| {
            Project::layer_visibility(&project.snapshot(), group)
                .unwrap()
                .visible
        };

        project
            .set_visibility(vec![group], Some(false), None)
            .await
            .unwrap();
        assert_eq!(project.undo.len(), 1);
        // The toggle is no step of its own and blocks none: the box can still be undone.
        project.undo().await.unwrap();
        assert!(project.snapshot().entity(layer).is_err());
        project.redo().await.unwrap();
        project
            .set_visibility(vec![group], Some(false), None)
            .await
            .unwrap();
        // A snapshot keeps the file open.
        drop(added);
        project.close().await;

        let project = Project::open("test".into(), path).await.unwrap();
        assert!(visible(&project));
    }

    #[test]
    fn raster_strokes_are_continuous_and_erasable() {
        let mut image = RgbaImage::new(32, 16);
        let points = [
            BrushPoint {
                x: 4.0,
                y: 8.0,
                diameter: 5.0,
            },
            BrushPoint {
                x: 28.0,
                y: 8.0,
                diameter: 5.0,
            },
        ];
        rasterize_stroke(
            &mut image,
            RasterStrokeMode::Paint,
            [210, 40, 20, 255],
            &points,
        );
        for x in 4..28 {
            assert_eq!(image.get_pixel(x, 8).0, [210, 40, 20, 255]);
        }

        rasterize_stroke(
            &mut image,
            RasterStrokeMode::Erase,
            [0, 0, 0, 0],
            &[BrushPoint {
                x: 16.0,
                y: 8.0,
                diameter: 5.0,
            }],
        );
        assert_eq!(image.get_pixel(16, 8)[3], 0);
        assert_eq!(image.get_pixel(4, 8)[3], 255);

        let mut white = RgbaImage::new(4, 4);
        rasterize_stroke(
            &mut white,
            RasterStrokeMode::Paint,
            [255, 255, 255, 255],
            &[BrushPoint {
                x: 2.0,
                y: 2.0,
                diameter: 3.0,
            }],
        );
        assert_eq!(white.get_pixel(2, 2).0, [255, 255, 255, 255]);
    }
}
