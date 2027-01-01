//! The single-file `.khr` project: one SQLite database holding the scene
//! checkpoint and its content-addressed blobs. This is the only module that
//! speaks SQL.
//!
//! The container carries OUR scene schema: a single state row (one serialized
//! scene checkpoint) plus a content-addressed blob table. It deliberately does
//! not adopt upstream's per-page layer tree — the single-Text-group scene is
//! a core design decision.

use std::{
    path::Path,
    str::FromStr,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use bytes::Bytes;
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};

use crate::{BlobId, DocumentId, Error, Result, Revision};

/// "KHFR" — Koharu (fork). Distinguishes our container from upstream's "KHRU":
/// both are SQLite files, but our page/scene schema differs, so the files must
/// never be confused.
const APPLICATION_ID: i32 = 0x4B48_4652;
/// The container version this build writes.
const VERSION: i64 = 1;
const MAX_PAYLOAD_BYTES: usize = 512 * 1024 * 1024;
/// Every real SQLite file starts with this; a shorter or different header is
/// not a container (SQLite itself opens short garbage files as empty).
const SQLITE_HEADER: &[u8; 16] = b"SQLite format 3\0";

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS project(
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  version INTEGER NOT NULL,
  document TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS state(
  singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
  revision INTEGER NOT NULL,
  payload BLOB NOT NULL,
  blobs TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS blobs(
  hash TEXT PRIMARY KEY,
  bytes BLOB NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS meta(
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT, WITHOUT ROWID;
";

/// How long opening keeps retrying a project another connection holds. A
/// predecessor instance can release its lock a moment after its own exit is
/// visible (tear-down of the browser process tree), which otherwise surfaces
/// as a spurious "project is already open for writing" right after a restart.
const LOCK_RETRY_BUDGET: Duration = Duration::from_secs(2);
const LOCK_RETRY_INTERVAL: Duration = Duration::from_millis(100);

/// Makes this connection the project's single owner. SQLite's exclusive
/// locking mode keeps its native file lock for the connection's lifetime, so
/// the `.khr` file needs no sidecar lock file; any other opener (this process
/// or another) gets `SQLITE_BUSY`, reported as [`Error::Locked`].
fn claim(connection: &Connection) -> Result<()> {
    // rusqlite waits 5 s on a busy database by default; the caller retries.
    connection
        .busy_timeout(Duration::ZERO)
        .map_err(Error::from)?;
    connection
        .pragma_update(None, "locking_mode", "EXCLUSIVE")
        .map_err(Error::from)?;
    match connection.execute_batch("BEGIN EXCLUSIVE; COMMIT;") {
        Err(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::DatabaseBusy =>
        {
            Err(Error::Locked)
        }
        other => other.map_err(Error::from),
    }
}

/// The persisted head of one project.
#[derive(Clone, Debug)]
pub(crate) struct StoredHead {
    pub document: DocumentId,
    pub revision: Revision,
    pub payload: Bytes,
    pub blobs: Vec<BlobId>,
}

/// A shared handle over one `.khr` file. rusqlite connections are not `Sync`,
/// so every access serializes on this mutex; all callers already run inside
/// blocking tasks.
#[derive(Clone)]
pub(crate) struct Database {
    connection: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Database").finish_non_exhaustive()
    }
}

impl Database {
    /// Creates the database file. Fails if one already exists, and leaves
    /// nothing behind when it cannot be set up.
    pub(crate) fn create(path: &Path, document: DocumentId) -> Result<Self> {
        if path.try_exists()? {
            return Err(Error::invalid("project file already exists"));
        }
        Self::set_up(path, document).inspect_err(|_| {
            // The connection closed with the failure. A file SQLite could not
            // write would list as a project that never opens.
            std::fs::remove_file(path).ok();
        })
    }

    fn set_up(path: &Path, document: DocumentId) -> Result<Self> {
        let connection = Connection::open(path)
            .with_context(|| format!("failed to create {}", path.display()))?;
        claim(&connection)?;
        initialize(&connection, document)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// Opens an existing database file, refusing anything that is not one of
    /// our containers.
    pub(crate) fn open(path: &Path) -> Result<Self> {
        if !path.is_file() {
            return Err(Error::NotAProject);
        }
        // SQLite opens a short garbage file as an empty database; a real
        // container always starts with its 16-byte magic, so check it first.
        let header = read_header(path)?;
        if header.as_slice() != SQLITE_HEADER.as_slice() {
            return Err(Error::NotAProject);
        }
        let deadline = Instant::now() + LOCK_RETRY_BUDGET;
        let connection = loop {
            let connection = Connection::open(path)
                .with_context(|| format!("failed to open {}", path.display()))?;
            match claim(&connection) {
                Ok(()) => break connection,
                Err(Error::Locked) if Instant::now() < deadline => {
                    drop(connection);
                    std::thread::sleep(LOCK_RETRY_INTERVAL);
                }
                Err(error) => return Err(error),
            }
        };
        let application_id: i32 = connection
            .query_row("PRAGMA application_id", [], |row| row.get(0))
            .map_err(Error::from)?;
        if application_id != APPLICATION_ID {
            return Err(Error::NotAProject);
        }
        let version: i64 = connection
            .query_row(
                "SELECT version FROM project WHERE singleton = 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(Error::from)?
            .ok_or(Error::NotAProject)?;
        if version != VERSION {
            return Err(Error::UnsupportedFormat(
                u32::try_from(version).unwrap_or(u32::MAX),
            ));
        }
        // Containers written before the `meta` table existed gain it here;
        // every statement in `SCHEMA` is `IF NOT EXISTS`.
        connection.execute_batch(SCHEMA).map_err(Error::from)?;
        Ok(Self {
            connection: Arc::new(Mutex::new(connection)),
        })
    }

    /// A project-level setting that lives outside the scene (and its undo
    /// history), or `None` if it was never set.
    pub(crate) fn meta(&self, key: &str) -> Result<Option<String>> {
        self.connection
            .lock()
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Error::from)
    }

    pub(crate) fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.connection
            .lock()
            .execute(
                "INSERT INTO meta(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = ?2",
                params![key, value],
            )
            .map(drop)
            .map_err(Error::from)
    }

    /// The persisted head, or `None` before the first save.
    pub(crate) fn head(&self) -> Result<Option<StoredHead>> {
        let connection = self.connection.lock();
        let row = connection
            .query_row(
                "SELECT
                    (SELECT document FROM project WHERE singleton = 1),
                    (SELECT revision FROM state WHERE singleton = 1),
                    (SELECT payload FROM state WHERE singleton = 1),
                    (SELECT blobs FROM state WHERE singleton = 1)",
                [],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<Vec<u8>>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(Error::from)?;
        let Some((Some(document), Some(revision), Some(payload), Some(blobs))) = row else {
            return Ok(None);
        };
        Ok(Some(StoredHead {
            document: document
                .parse()
                .map_err(|_| Error::invalid("stored document id is invalid"))?,
            revision: Revision::new(u64::try_from(revision).unwrap_or(0)),
            payload: payload.into(),
            blobs: decode_blob_ids(&blobs)?,
        }))
    }

    /// Writes the head and every not-yet-stored blob in one transaction. Blobs
    /// the head drops are left in place — garbage collection is explicit
    /// (`reap` through `collect_garbage`), because live states still lease
    /// them.
    pub(crate) fn save_head(
        &self,
        document: DocumentId,
        revision: Revision,
        payload: &[u8],
        blobs: &[BlobId],
        writes: &[(BlobId, Bytes)],
    ) -> Result<()> {
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(Error::invalid("scene payload exceeds the maximum size"));
        }
        let blobs_json = encode_blob_ids(blobs)?;
        let mut connection = self.connection.lock();
        let transaction = connection.transaction().map_err(Error::from)?;
        for (id, bytes) in writes {
            transaction
                .execute(
                    "INSERT INTO blobs(hash, bytes) VALUES (?1, ?2)",
                    params![id.to_string(), bytes.as_ref()],
                )
                .map_err(Error::from)?;
        }
        transaction
            .execute(
                "INSERT INTO project(singleton, version, document) VALUES (1, ?1, ?2)
                 ON CONFLICT(singleton) DO UPDATE SET version = ?1, document = ?2",
                params![VERSION, document.to_string()],
            )
            .map_err(Error::from)?;
        transaction
            .execute(
                "INSERT INTO state(singleton, revision, payload, blobs) VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(singleton) DO UPDATE SET revision = ?1, payload = ?2, blobs = ?3",
                params![
                    i64::try_from(revision.get()).unwrap_or(i64::MAX),
                    payload,
                    blobs_json
                ],
            )
            .map_err(Error::from)?;
        transaction.commit().map_err(Error::from)?;
        Ok(())
    }

    /// One blob's bytes.
    pub(crate) fn read_blob(&self, id: BlobId) -> Result<Vec<u8>> {
        let connection = self.connection.lock();
        let bytes = connection
            .query_row(
                "SELECT bytes FROM blobs WHERE hash = ?1",
                params![id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(Error::from)?
            .ok_or(Error::BlobNotFound(id))?;
        Ok(bytes)
    }

    /// Whether a blob with this hash is stored.
    pub(crate) fn blob_exists(&self, id: BlobId) -> Result<bool> {
        let connection = self.connection.lock();
        // Opening a project asks once per blob, so the statement is kept.
        let exists = connection
            .prepare_cached("SELECT 1 FROM blobs WHERE hash = ?1")
            .map_err(Error::from)?
            .query_row(params![id.to_string()], |row| row.get::<_, i64>(0))
            .optional()
            .map_err(Error::from)?
            .is_some();
        Ok(exists)
    }

    /// Deletes blobs the given hashes do not cover, reporting how many and how
    /// many bytes they held.
    pub(crate) fn reap(&self, keep: &[BlobId]) -> Result<(usize, u64)> {
        let mut connection = self.connection.lock();
        let transaction = connection.transaction().map_err(Error::from)?;
        let report = reap_unreferenced(&transaction, keep)?;
        transaction.commit().map_err(Error::from)?;
        Ok(report)
    }

    /// Rewrites the file without its free pages when at least `min_reclaim`
    /// bytes of them have piled up, reporting whether it did. `reap` only
    /// deletes rows, and SQLite keeps the emptied pages inside the file
    /// (`auto_vacuum` is off), so a collected project would otherwise stay as
    /// large on disk as it was before.
    pub(crate) fn compact(&self, min_reclaim: u64) -> Result<bool> {
        let connection = self.connection.lock();
        let pragma = |name: &str| -> Result<i64> {
            connection
                .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
                .map_err(Error::from)
        };
        let reclaimable =
            u64::try_from(pragma("page_size")?.saturating_mul(pragma("freelist_count")?))
                .unwrap_or(0);
        if reclaimable == 0 || reclaimable < min_reclaim {
            return Ok(false);
        }
        connection.execute_batch("VACUUM").map_err(Error::from)?;
        Ok(true)
    }
}

fn initialize(connection: &Connection, document: DocumentId) -> Result<()> {
    connection.execute_batch(SCHEMA).map_err(Error::from)?;
    connection
        .pragma_update(None, "application_id", APPLICATION_ID)
        .map_err(Error::from)?;
    connection
        .execute(
            "INSERT INTO project(singleton, version, document) VALUES (1, ?1, ?2)",
            params![VERSION, document.to_string()],
        )
        .map_err(Error::from)?;
    Ok(())
}

fn encode_blob_ids(blobs: &[BlobId]) -> Result<String> {
    let hexes: Vec<String> = blobs.iter().map(|id| id.to_string()).collect();
    serde_json::to_string(&hexes).map_err(Error::from)
}

fn decode_blob_ids(json: &str) -> Result<Vec<BlobId>> {
    let hexes: Vec<String> = serde_json::from_str(json).map_err(Error::from)?;
    hexes
        .iter()
        .map(|hex| BlobId::from_str(hex).map_err(|_| Error::invalid("stored blob id is invalid")))
        .collect()
}

/// Deletes blobs whose hash the head no longer names, returning how many and
/// how many bytes they held.
fn reap_unreferenced(
    transaction: &rusqlite::Transaction<'_>,
    keep: &[BlobId],
) -> Result<(usize, u64)> {
    let hashes: Vec<String> = keep.iter().map(|id| id.to_string()).collect();
    let keep_json = serde_json::to_string(&hashes).map_err(Error::from)?;
    // A JSON array string bridges the missing array binding: parse it inside
    // SQLite through json_each.
    let doomed = transaction
        .prepare(
            "SELECT hash, LENGTH(bytes) FROM blobs
             WHERE hash NOT IN (SELECT value FROM json_each(?1))",
        )
        .map_err(Error::from)?
        .query_map(params![keep_json], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(Error::from)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(Error::from)?;
    for (hash, _) in &doomed {
        transaction
            .execute("DELETE FROM blobs WHERE hash = ?1", params![hash])
            .map_err(Error::from)?;
    }
    let removed = doomed.len();
    let bytes = doomed
        .iter()
        .map(|(_, size)| u64::try_from(*size).unwrap_or(0))
        .sum();
    Ok((removed, bytes))
}

/// The first 16 bytes of a file, or `None` if it is shorter.
fn read_header(path: &Path) -> Result<Vec<u8>> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path).map_err(Error::from)?;
    let mut header = [0u8; 16];
    let read = file.read(&mut header).map_err(Error::from)?;
    Ok(header[..read].to_vec())
}
