use anyhow::{Context as _, Result};
use futures::stream::{self, StreamExt as _};
use image::{
    ExtendedColorType, ImageEncoder as _, ImageFormat,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use koharu_psd::{PsdExportOptions, export_page};
use koharu_rasterizer::{RasterOptions, Rasterizer};
use koharu_renderer::Renderer;
use koharu_scene::{AssetRole, EntityId, Snapshot};
use serde::Deserialize;
use specta::Type;
use std::{io::Write as _, path::PathBuf, sync::Arc};
use tauri::{State, WebviewWindow, ipc::IpcResponse};
use tauri_runtime_cef::CefRuntime;
use tempfile::{NamedTempFile, TempDir};

use super::{Error, project::CurrentProject};
use koharu_desktop::Desktop;

const THUMBNAIL_EDGE: u32 = 128;

#[derive(Type)]
#[specta(transparent)]
pub(crate) struct ThumbnailBytes(#[specta(type = Vec<u8>)] Vec<u8>);

impl IpcResponse for ThumbnailBytes {
    fn body(self) -> tauri::Result<tauri::ipc::InvokeResponseBody> {
        Ok(self.0.into())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    Png,
    Psd,
    Cbz,
}

#[tauri::command]
pub(crate) async fn export(
    window: WebviewWindow<CefRuntime>,
    format: ExportFormat,
    project: State<'_, CurrentProject>,
    desktop: State<'_, Desktop>,
) -> std::result::Result<(), Error> {
    let (name, snapshot) = {
        let project = project.project.lock().await;
        let project = project.as_ref().context("no project is open")?;
        (project.name.clone(), project.snapshot())
    };
    let pages = snapshot.pages().map(|page| page.id()).collect::<Vec<_>>();
    if pages.is_empty() {
        return Err(anyhow::anyhow!("there are no pages to export").into());
    }
    let dialog = rfd::AsyncFileDialog::new().set_parent(&window);
    let destination = match format {
        ExportFormat::Png | ExportFormat::Psd => dialog.pick_folder().await,
        ExportFormat::Cbz => {
            dialog
                .add_filter("Comic Book Archive", &["cbz"])
                .set_file_name(format!("{name}.cbz"))
                .save_file()
                .await
        }
    };
    let Some(destination) = destination.map(|destination| destination.path().to_owned()) else {
        return Ok(());
    };
    let renderer = desktop.renderer();
    let rasterizer = desktop.rasterizer().await?;
    // A page holds its decoded layers and finished file in memory, so only as
    // many are in flight as can be encoded at once, and each is written as soon
    // as those before it are.
    let in_flight = std::thread::available_parallelism()
        .map_or(2, usize::from)
        .clamp(2, 16);
    let mut files = stream::iter(pages.clone().into_iter().map(|page| {
        let renderer = renderer.clone();
        let rasterizer = Arc::clone(&rasterizer);
        let snapshot = snapshot.clone();
        async move { encode_page(&renderer, rasterizer, &snapshot, page, format).await }
    }))
    .buffered(in_flight)
    .zip(stream::iter(pages.into_iter().enumerate()));
    let mut output = tokio_rayon::spawn(move || Output::create(destination, format)).await?;
    let extension = match format {
        ExportFormat::Png | ExportFormat::Cbz => "png",
        ExportFormat::Psd => "psd",
    };
    let width = snapshot.pages().len().to_string().len().max(4);
    while let Some((bytes, (index, page_id))) = files.next().await {
        let bytes = bytes?;
        let page = snapshot.page(page_id)?.page()?;
        let name = format!(
            "{:0width$}_{}.{extension}",
            index + 1,
            file_stem(&page.label)
        );
        output = tokio_rayon::spawn(move || -> Result<Output> {
            output.write(name, &bytes)?;
            Ok(output)
        })
        .await?;
    }
    tokio_rayon::spawn(move || output.finish()).await?;
    Ok(())
}

/// A page's label as part of a file name.
fn file_stem(label: &str) -> String {
    // A page's number goes before it, so this stays well within what one name may hold.
    const LIMIT: usize = 100;
    let label = label
        .trim()
        .trim_end_matches(|character: char| character == '.' || character.is_whitespace());
    // Imported pages are labelled with their files' names. Any other dot is the user's.
    let label = label
        .rsplit_once('.')
        .filter(|(_, extension)| ImageFormat::from_extension(extension).is_some())
        .map_or(label, |(stem, _)| stem);
    let stem = label
        .chars()
        .take(LIMIT)
        .map(|character| {
            if character.is_control() || r#"<>:"/\|?*"#.contains(character) {
                '_'
            } else {
                character
            }
        })
        .collect::<String>();
    if stem.is_empty() {
        "page".to_owned()
    } else {
        stem
    }
}

/// Renders one page and encodes it as the file the export holds for it.
async fn encode_page(
    renderer: &Renderer,
    rasterizer: Arc<Rasterizer>,
    snapshot: &Snapshot,
    page: EntityId,
    format: ExportFormat,
) -> Result<Vec<u8>> {
    let frame = renderer.render(snapshot, page).await?;
    match format {
        ExportFormat::Png | ExportFormat::Cbz => {
            tokio_rayon::spawn(move || -> Result<Vec<u8>> {
                let image = rasterizer
                    .rasterize(&frame.raster_frame()?, RasterOptions::default())?
                    .image;
                let mut bytes = Vec::new();
                // `Best` takes three times as long for files about 1% smaller.
                PngEncoder::new_with_quality(
                    &mut bytes,
                    CompressionType::Default,
                    FilterType::Adaptive,
                )
                .write_image(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                    ExtendedColorType::Rgba8,
                )?;
                Ok(bytes)
            })
            .await
        }
        ExportFormat::Psd => {
            Ok(export_page(rasterizer, snapshot, &frame, &PsdExportOptions::default()).await?)
        }
    }
}

/// Where an export's files go. Nothing appears at the destination until every
/// page has been written, so a page that fails leaves it as it was. A folder's
/// files are then moved in one at a time.
enum Output {
    Archive {
        archive: Box<zip::ZipWriter<NamedTempFile>>,
        destination: PathBuf,
    },
    Folder {
        staging: TempDir,
        names: Vec<String>,
        destination: PathBuf,
    },
}

impl Output {
    fn create(destination: PathBuf, format: ExportFormat) -> Result<Self> {
        Ok(match format {
            ExportFormat::Cbz => {
                let directory = destination.parent().context("archive path has no parent")?;
                Self::Archive {
                    archive: Box::new(zip::ZipWriter::new(NamedTempFile::new_in(directory)?)),
                    destination,
                }
            }
            ExportFormat::Png | ExportFormat::Psd => Self::Folder {
                staging: TempDir::with_prefix_in(".koharu-export-", &destination)?,
                names: Vec::new(),
                destination,
            },
        })
    }

    fn write(&mut self, name: String, bytes: &[u8]) -> Result<()> {
        match self {
            Self::Archive { archive, .. } => {
                // PNG data is already compressed.
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                archive.start_file(name, options)?;
                archive.write_all(bytes)?;
            }
            Self::Folder { staging, names, .. } => {
                std::fs::write(staging.path().join(&name), bytes)?;
                names.push(name);
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self {
            Self::Archive {
                archive,
                destination,
            } => {
                archive.finish()?.persist(destination)?;
            }
            Self::Folder {
                staging,
                names,
                destination,
            } => {
                for name in names {
                    let (from, to) = (staging.path().join(&name), destination.join(&name));
                    // A file another program holds open can refuse to be
                    // replaced and still take new content.
                    if std::fs::rename(&from, &to).is_err() {
                        std::fs::copy(&from, &to)
                            .with_context(|| format!("failed to write {}", to.display()))?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[tauri::command]
pub(crate) async fn get_thumbnail(
    page: EntityId,
    project: State<'_, CurrentProject>,
) -> std::result::Result<ThumbnailBytes, Error> {
    let snapshot = project
        .project
        .lock()
        .await
        .as_ref()
        .context("no project is open")?
        .snapshot();
    snapshot.page(page)?;
    let blob = snapshot
        .asset(page, &AssetRole::new("source")?)?
        .with_context(|| format!("page {page} has no source image"))?
        .blob;
    let bytes = snapshot.read_blob(blob).await?;
    let bytes = tokio_rayon::spawn(move || -> Result<Vec<u8>> {
        let image = image::load_from_memory(&bytes).context("failed to decode source image")?;
        if image.width() == 0 || image.height() == 0 {
            return Err(anyhow::anyhow!("source image is empty"));
        }
        let image = image.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE).to_rgba8();
        let encoder = webp::Encoder::from_rgba(image.as_raw(), image.width(), image.height());
        Ok(encoder.encode(80.0).to_vec())
    })
    .await?;
    Ok(ThumbnailBytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(directory: &std::path::Path) -> Vec<String> {
        let mut names = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn a_page_label_becomes_a_safe_file_name() {
        assert_eq!(file_stem("003.PNG"), "003");
        assert_eq!(file_stem("v1.5 cover"), "v1.5 cover");
        assert_eq!(file_stem(" a/b\tc?. "), "a_b_c_");
        assert_eq!(file_stem("..."), "page");
        assert_eq!(file_stem(&"x".repeat(400)).len(), 100);
    }

    #[test]
    fn a_folder_export_changes_nothing_until_it_finishes() {
        let directory = tempfile::tempdir().unwrap();
        let existing = directory.path().join("1.png");
        std::fs::write(&existing, "old").unwrap();
        let start = || {
            let mut output =
                Output::create(directory.path().to_owned(), ExportFormat::Png).unwrap();
            output.write("1.png".to_owned(), b"new").unwrap();
            output.write("2.png".to_owned(), b"second").unwrap();
            output
        };

        drop(start());
        assert_eq!(listing(directory.path()), ["1.png"]);
        assert_eq!(std::fs::read(&existing).unwrap(), b"old");

        start().finish().unwrap();
        assert_eq!(listing(directory.path()), ["1.png", "2.png"]);
        assert_eq!(std::fs::read(&existing).unwrap(), b"new");
    }

    #[test]
    fn an_archive_export_changes_nothing_until_it_finishes() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("book.cbz");
        std::fs::write(&destination, "old").unwrap();
        let start = || {
            let mut output = Output::create(destination.clone(), ExportFormat::Cbz).unwrap();
            output.write("1.png".to_owned(), b"new").unwrap();
            output
        };

        drop(start());
        assert_eq!(listing(directory.path()), ["book.cbz"]);
        assert_eq!(std::fs::read(&destination).unwrap(), b"old");

        start().finish().unwrap();
        assert_eq!(listing(directory.path()), ["book.cbz"]);
        let file = std::fs::File::open(&destination).unwrap();
        assert_eq!(zip::ZipArchive::new(file).unwrap().len(), 1);
    }
}
