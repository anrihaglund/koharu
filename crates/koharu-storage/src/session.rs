use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use bytes::Bytes;
use parking_lot::RwLock;
use tempfile::TempDir;
use tokio::sync::Mutex;

use crate::{
    BlobId, Blobs, DocumentId, Error, Result, Revision,
    blobs::BlobStore,
    legacy,
    sqlite::{Database as Db, StoredHead},
};

#[derive(Clone, Debug)]
struct Head {
    stored: Arc<StoredHead>,
}

struct Inner {
    file: PathBuf,
    blobs: Arc<BlobStore>,
    head: RwLock<Head>,
    /// Held by the blocking task that writes, not by the future awaiting it:
    /// cancelling that future does not stop the write.
    writer: Arc<Mutex<()>>,
}

/// One open project. Clones share the same writer lock and durable head.
#[derive(Clone)]
pub struct Session {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let head = self.inner.head.read();
        formatter
            .debug_struct("Session")
            .field("document", &head.stored.document)
            .field("revision", &head.stored.revision)
            .field("file", &self.inner.file)
            .finish_non_exhaustive()
    }
}

/// One immutable serialized scene state and its complete blob closure.
#[derive(Clone, Debug)]
pub struct State {
    document: DocumentId,
    revision: Revision,
    payload: Bytes,
    blobs: Blobs,
}

impl State {
    #[must_use]
    pub const fn document_id(&self) -> DocumentId {
        self.document
    }

    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    #[must_use]
    pub fn payload(&self) -> &Bytes {
        &self.payload
    }

    #[must_use]
    pub const fn blobs(&self) -> &Blobs {
        &self.blobs
    }

    /// Builds another immutable state while retaining still-referenced pending
    /// content from this state. `available` contains bytes already produced by
    /// the edit; storage determines which of them actually need publication.
    pub fn update(
        &self,
        revision: Revision,
        payload: Bytes,
        referenced: impl IntoIterator<Item = BlobId>,
        available: impl IntoIterator<Item = (BlobId, Bytes)>,
    ) -> Result<Self> {
        let referenced = referenced.into_iter().collect::<BTreeSet<_>>();
        let blobs = self.blobs.derive(referenced, available)?;
        Ok(Self {
            document: self.document,
            revision,
            payload,
            blobs,
        })
    }
}

/// Free space below this is not worth rewriting the whole file to give back.
const COMPACT_THRESHOLD: u64 = 1024 * 1024;

/// What a collection removed. `bytes` counts blob content; the file itself
/// shrinks only when [`Session::collect_garbage`] also compacted it.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct GcReport {
    pub blobs: usize,
    pub bytes: u64,
}

impl Session {
    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display(), document = %document))]
    pub async fn create(
        path: impl AsRef<Path>,
        document: DocumentId,
        payload: Bytes,
    ) -> Result<Self> {
        let path = path.as_ref().to_owned();
        tokio::task::spawn_blocking(move || create_project(path, document, payload, None))
            .await
            .context("project creation task failed")?
    }

    /// Opens a project. The path is a single-file `.khr` container; a
    /// `.khrproj` folder from before the container is converted to one in
    /// place (the folder is renamed to a `.backup` and kept).
    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display()))]
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_owned();
        tokio::task::spawn_blocking(move || open_project(path, None))
            .await
            .context("project open task failed")?
    }

    pub async fn memory(document: DocumentId, payload: Bytes) -> Result<Self> {
        tokio::task::spawn_blocking(move || {
            let temporary = tempfile::tempdir()?;
            create_project(
                temporary.path().join("memory.khr"),
                document,
                payload,
                Some(temporary),
            )
        })
        .await
        .context("temporary project creation task failed")?
    }

    #[must_use]
    pub fn document_id(&self) -> DocumentId {
        self.inner.head.read().stored.document
    }

    #[must_use]
    pub fn revision(&self) -> Revision {
        self.inner.head.read().stored.revision
    }

    /// Reads a project-level setting kept beside the scene (not part of undo
    /// history or revisions).
    pub async fn meta(&self, key: &str) -> Result<Option<String>> {
        let database = self.inner.blobs.database().clone();
        let key = key.to_owned();
        tokio::task::spawn_blocking(move || database.meta(&key))
            .await
            .context("project setting read task failed")?
    }

    pub async fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let database = self.inner.blobs.database().clone();
        let (key, value) = (key.to_owned(), value.to_owned());
        tokio::task::spawn_blocking(move || database.set_meta(&key, &value))
            .await
            .context("project setting write task failed")?
    }

    pub async fn load(&self) -> Result<State> {
        let stored = self.inner.head.read().stored.clone();
        let referenced = stored.blobs.iter().copied().collect();
        let blobs = self.inner.blobs.durable_scope(referenced)?;
        Ok(State {
            document: stored.document,
            revision: stored.revision,
            payload: stored.payload.clone(),
            blobs,
        })
    }

    /// Publishes the new head and every not-yet-stored blob in one SQLite
    /// transaction. The returned state has a durable blob scope and drops
    /// pending byte owners.
    #[tracing::instrument(level = "info", skip_all, fields(document = %state.document, revision = %state.revision))]
    pub async fn save(&self, state: &State) -> Result<State> {
        if state.document != self.document_id() {
            return Err(Error::DocumentMismatch {
                state: state.document,
                session: self.document_id(),
            });
        }
        if !state.blobs.belongs_to(&self.inner.blobs) {
            return Err(Error::invalid("state blobs belong to another session"));
        }

        let writer = self.inner.writer.clone().lock_owned().await;
        let current = self.inner.head.read().clone();
        if state.revision <= current.stored.revision {
            return Err(Error::RevisionConflict {
                current: current.stored.revision,
                proposed: state.revision,
            });
        }

        let inner = self.inner.clone();
        let document = state.document;
        let revision = state.revision;
        let payload = state.payload.clone();
        let blobs = state.blobs.clone();
        tokio::task::spawn_blocking(move || {
            let _writer = writer;
            let store = &inner.blobs;
            let writes = store.missing_writes(&blobs, &current.stored.blobs)?;
            let stored = StoredHead {
                document,
                revision,
                blobs: blobs.ids().collect(),
                payload,
            };
            store.database().save_head(
                stored.document,
                stored.revision,
                &stored.payload,
                &stored.blobs,
                &writes,
            )?;
            // With the commit, so the head never lags behind the file.
            inner.head.write().stored = Arc::new(stored);
            Ok::<_, Error>(())
        })
        .await
        .context("project save task failed")??;

        let durable = self
            .inner
            .blobs
            .scope(state.blobs.ids().collect(), BTreeMap::new())?;
        Ok(State {
            document,
            revision,
            payload: state.payload.clone(),
            blobs: durable,
        })
    }

    /// Deletes every blob neither the stored head nor a live state leases, then
    /// compacts the file so the space goes back to the disk. Never runs inside
    /// a save. Compaction rewrites the file, so it needs temporary disk space
    /// of up to the file's size and is skipped when under 1 MiB would come back.
    #[tracing::instrument(level = "info", skip_all)]
    pub async fn collect_garbage(&self) -> Result<GcReport> {
        self.collect(true).await
    }

    /// Like [`Session::collect_garbage`], but leaves the file as large as it
    /// is. SQLite reuses the emptied pages for the next blobs, so the file
    /// stops growing without the pause of rewriting it. For use while a
    /// project is open; closing it compacts.
    #[tracing::instrument(level = "info", skip_all)]
    pub async fn collect_garbage_in_place(&self) -> Result<GcReport> {
        self.collect(false).await
    }

    async fn collect(&self, compact: bool) -> Result<GcReport> {
        let writer = self.inner.writer.clone().lock_owned().await;
        let stored = self.inner.head.read().stored.clone();
        let store = self.inner.blobs.clone();
        tokio::task::spawn_blocking(move || {
            let _writer = writer;
            let saved: BTreeSet<BlobId> = stored.blobs.iter().copied().collect();
            let (blobs, bytes) = store.collect(saved)?;
            if compact {
                store.database().compact(COMPACT_THRESHOLD)?;
            }
            Ok::<_, Error>(GcReport { blobs, bytes })
        })
        .await
        .context("storage garbage collection task failed")?
    }

    #[cfg(test)]
    pub(crate) fn lease_count(&self) -> usize {
        self.inner.blobs.lease_count()
    }
}

/// Rolls back a write that a crash interrupted, so that the `.khr` file alone
/// is the whole project. SQLite keeps what that takes in a journal it finds by
/// the file's name, so call this before moving, copying or deleting a closed
/// project. A file that is not one of ours has nothing to roll back.
pub fn settle(path: impl AsRef<Path>) -> Result<()> {
    match Db::open(path.as_ref()) {
        Ok(_) | Err(Error::NotAProject | Error::UnsupportedFormat(_)) => Ok(()),
        Err(error) => Err(error),
    }
}

fn create_project(
    file: PathBuf,
    document: DocumentId,
    payload: Bytes,
    temporary: Option<TempDir>,
) -> Result<Session> {
    let database = Db::create(&file, document)?;
    let stored = StoredHead {
        document,
        revision: Revision::ZERO,
        blobs: Vec::new(),
        payload,
    };
    database.save_head(
        document,
        Revision::ZERO,
        &stored.payload,
        &stored.blobs,
        &[],
    )?;
    Ok(Session {
        inner: Arc::new(Inner {
            blobs: Arc::new(BlobStore::new(database, temporary)),
            file,
            head: RwLock::new(Head {
                stored: Arc::new(stored),
            }),
            writer: Arc::default(),
        }),
    })
}

fn open_project(path: PathBuf, temporary: Option<TempDir>) -> Result<Session> {
    // A pre-container project folder is converted to a single file beside it.
    // A `.khr` whose folder is still there goes the same way, because a
    // conversion may have stopped half way through writing it.
    let file = if path.is_dir() {
        convert_folder(&path)?
    } else {
        let folder = path.with_extension("khrproj");
        if path.extension().is_some_and(|extension| extension == "khr") && folder.is_dir() {
            convert_folder(&folder)?
        } else {
            path
        }
    };
    let database = Db::open(&file)?;
    // Builds that locked through a sidecar file left an empty one behind.
    fs::remove_file(sidecar(&file, ".lock")).ok();
    let stored = database.head()?.ok_or(Error::NotAProject)?;
    let store = Arc::new(BlobStore::new(database, temporary));
    let ids: BTreeSet<BlobId> = stored.blobs.iter().copied().collect();
    store.verify_references(&ids)?;
    Ok(Session {
        inner: Arc::new(Inner {
            blobs: store,
            file,
            head: RwLock::new(Head {
                stored: Arc::new(stored),
            }),
            writer: Arc::default(),
        }),
    })
}

/// Converts a legacy `.khrproj` folder into a single-file `.khr` next to it,
/// then renames the folder to `<name>.khrproj.backup`. Returns the new file's
/// path.
fn convert_folder(folder: &Path) -> Result<PathBuf> {
    let folder_name = folder
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::invalid("project folder has no name"))?;
    let name = folder_name.strip_suffix(".khrproj").unwrap_or(folder_name);
    let file = folder.with_file_name(format!("{name}.khr"));
    if file.try_exists()? {
        // Already converted, unless that stopped before writing the state:
        // such a file holds nothing of the project.
        if Db::open(&file)?.head()?.is_some() {
            return Ok(file);
        }
        fs::remove_file(&file)?;
    }

    let mut candidates = Vec::new();
    let mut first_error = None;
    for slot in [legacy::Slot::A, legacy::Slot::B] {
        match legacy::load(folder, slot) {
            Ok(Some(state)) => candidates.push(state),
            Ok(None) => {}
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    candidates.sort_by_key(|state| std::cmp::Reverse(state.revision));
    // There are two slots so that a torn newest one can be skipped: as the
    // folder's opener did, take the newest whose blobs are all there. Any
    // other read failure may pass, so it fails the conversion instead of
    // settling on an older revision.
    let mut selected = None;
    for state in candidates {
        let writes = state
            .blobs
            .iter()
            .map(|id| Ok((*id, Bytes::from(legacy::read_blob(folder, *id)?))))
            .collect::<Result<Vec<_>>>();
        match writes {
            Ok(writes) => {
                selected = Some((state, writes));
                break;
            }
            Err(error @ Error::BlobNotFound(_)) => {
                first_error.get_or_insert(error);
            }
            Err(error) => return Err(error),
        }
    }
    let (stored, writes) = selected.ok_or_else(|| first_error.unwrap_or(Error::NotAProject))?;

    // Written under another name and renamed into place once complete.
    let staged = folder.with_file_name(format!("{name}.khr.converting"));
    if staged.try_exists()? {
        fs::remove_file(&staged)?;
    }
    let result = Db::create(&staged, stored.document)
        // The database closes with the closure, before the rename.
        .and_then(|database| {
            database.save_head(
                stored.document,
                stored.revision,
                &stored.payload,
                &stored.blobs,
                &writes,
            )
        })
        .and_then(|()| fs::rename(&staged, &file).map_err(Error::from));
    if result.is_err() {
        fs::remove_file(&staged).ok();
    }
    result.with_context(|| format!("failed to write {}", file.display()))?;

    let backup = folder.with_file_name(format!("{name}.khrproj.backup"));
    fs::rename(folder, &backup)
        .with_context(|| format!("failed to retire {}", folder.display()))?;
    // Older converters locked the legacy folder through a sibling lock file.
    fs::remove_file(folder.with_file_name(format!("{name}.khrproj.lock"))).ok();
    tracing::info!(file = %file.display(), "project converted to the single-file container");
    Ok(file)
}

/// `<file><suffix>` next to the project file, for stale sidecars of older builds.
fn sidecar(file: &Path, suffix: &str) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    file.with_file_name(name)
}
