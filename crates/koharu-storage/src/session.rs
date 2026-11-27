use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::Arc,
};

use anyhow::Context as _;
use bytes::Bytes;
use fs4::FileExt;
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
    writer: Mutex<()>,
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
            create_project(temporary.path().join("memory.khr"), document, payload, Some(temporary))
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

    pub async fn load(&self) -> Result<State> {
        let stored = self.inner.head.read().stored.clone();
        let referenced = stored.blobs.iter().copied().collect();
        let blobs = self.inner.blobs.durable_scope(referenced)?;
        Ok(State {
            document: stored.document,
            revision: stored.revision,
            payload: Bytes::from(stored.payload.clone()),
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

        let _writer = self.inner.writer.lock().await;
        let current = self.inner.head.read().clone();
        if state.revision <= current.stored.revision {
            return Err(Error::RevisionConflict {
                current: current.stored.revision,
                proposed: state.revision,
            });
        }

        let store = self.inner.blobs.clone();
        let document = state.document;
        let revision = state.revision;
        let payload = state.payload.clone();
        let blobs = state.blobs.clone();
        let stored = tokio::task::spawn_blocking(move || {
            let writes = store.missing_writes(&blobs)?;
            let stored = StoredHead {
                document,
                revision,
                blobs: blobs.ids().collect(),
                payload: payload.to_vec(),
            };
            store.database().save_head(
                stored.document,
                stored.revision,
                &stored.payload,
                &stored.blobs,
                &writes,
            )?;
            Ok::<_, Error>(stored)
        })
        .await
        .context("project save task failed")??;

        self.inner.head.write().clone_from(&Head {
            stored: Arc::new(stored),
        });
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

    #[tracing::instrument(level = "info", skip_all)]
    pub async fn collect_garbage(&self) -> Result<GcReport> {
        let _writer = self.inner.writer.lock().await;
        let stored = self.inner.head.read().stored.clone();
        let store = self.inner.blobs.clone();
        tokio::task::spawn_blocking(move || {
            let saved: BTreeSet<BlobId> = stored.blobs.iter().copied().collect();
            let (blobs, bytes) = store.collect(saved)?;
            Ok::<_, Error>(GcReport { blobs, bytes })
        })
        .await
        .context("storage garbage collection task failed")?
    }
}

fn create_project(
    file: PathBuf,
    document: DocumentId,
    payload: Bytes,
    temporary: Option<TempDir>,
) -> Result<Session> {
    let lock = lock_project(&file)?;
    let database = Db::create(&file, document)?;
    let stored = StoredHead {
        document,
        revision: Revision::ZERO,
        blobs: Vec::new(),
        payload: payload.to_vec(),
    };
    database.save_head(document, Revision::ZERO, &stored.payload, &stored.blobs, &[])?;
    Ok(Session {
        inner: Arc::new(Inner {
            blobs: Arc::new(BlobStore::new(database, lock, temporary)),
            file,
            head: RwLock::new(Head {
                stored: Arc::new(stored),
            }),
            writer: Mutex::new(()),
        }),
    })
}

fn open_project(path: PathBuf, temporary: Option<TempDir>) -> Result<Session> {
    let (file, temporary) = if path.is_dir() {
        // A pre-container project folder: convert it to a single file in
        // place, keeping the folder as a `.backup`.
        let file = convert_folder(&path)?;
        (file, temporary)
    } else {
        (path, temporary)
    };
    let lock = lock_project_with_retry(&file, LOCK_RETRY_BUDGET)?;
    let database = Db::open(&file)?;
    let stored = database
        .head()?
        .ok_or(Error::NotAProject)?;
    let store = Arc::new(BlobStore::new(database, lock, temporary));
    let ids: BTreeSet<BlobId> = stored.blobs.iter().copied().collect();
    store.verify_references(&ids)?;
    Ok(Session {
        inner: Arc::new(Inner {
            blobs: store,
            file,
            head: RwLock::new(Head {
                stored: Arc::new(stored),
            }),
            writer: Mutex::new(()),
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
    let name = folder_name
        .strip_suffix(".khrproj")
        .unwrap_or(folder_name);
    let file = folder.with_file_name(format!("{name}.khr"));
    if file.try_exists()? {
        // Already converted by an earlier attempt.
        return Ok(file);
    }

    // Highest valid legacy revision wins, mirroring the old open order.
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
    let stored = candidates.into_iter().next().ok_or_else(|| {
        first_error.unwrap_or(Error::NotAProject)
    })?;

    let lock = lock_project(folder)?;
    let database = Db::create(&file, stored.document)?;
    let writes = stored
        .blobs
        .iter()
        .filter_map(|id| legacy::read_blob(folder, *id).ok().map(|bytes| (*id, bytes)))
        .collect::<Vec<_>>();
    let result = database.save_head(
        stored.document,
        stored.revision,
        &stored.payload,
        &stored.blobs,
        &writes,
    );
    drop(lock);
    result.with_context(|| format!("failed to write {}", file.display()))?;

    let backup = folder.with_file_name(format!("{name}.khrproj.backup"));
    fs::rename(folder, &backup)
        .with_context(|| format!("failed to retire {}", folder.display()))?;
    // The converter locked the legacy folder through a sibling lock file; the
    // renamed backup no longer needs it.
    let legacy_lock = folder.with_file_name(format!("{name}.khrproj.lock"));
    fs::remove_file(legacy_lock).ok();
    tracing::info!(file = %file.display(), "project converted to the single-file container");
    Ok(file)
}

fn lock_project(file: &Path) -> Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path(file))?;
    FileExt::try_lock(&lock).map_err(|error| match error {
        fs4::TryLockError::WouldBlock => Error::Locked,
        fs4::TryLockError::Error(error) => Error::Io(error),
    })?;
    Ok(lock)
}

fn lock_path(file: &Path) -> PathBuf {
    let mut name = file
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project")
        .to_owned();
    name.push_str(".lock");
    file.with_file_name(name)
}

/// How long opening keeps retrying a contended project lock. A predecessor
/// instance can release the OS lock a moment after its own exit is visible
/// (tear-down of the browser process tree), which otherwise surfaces as a
/// spurious "project is already open for writing" right after a restart.
const LOCK_RETRY_BUDGET: std::time::Duration = std::time::Duration::from_secs(2);
const LOCK_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

fn lock_project_with_retry(file: &Path, budget: std::time::Duration) -> Result<File> {
    let deadline = std::time::Instant::now() + budget;
    loop {
        match lock_project(file) {
            Ok(file) => return Ok(file),
            Err(Error::Locked) if std::time::Instant::now() < deadline => {
                std::thread::sleep(LOCK_RETRY_INTERVAL);
            }
            Err(error) => return Err(error),
        }
    }
}
