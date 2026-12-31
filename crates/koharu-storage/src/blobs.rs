use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    sync::{Arc, Weak},
};

use anyhow::Context as _;
use bytes::Bytes;
use parking_lot::Mutex;
use tempfile::TempDir;

use crate::{BlobId, Error, Result, sqlite::Database};

pub(crate) struct BlobStore {
    database: Database,
    _temporary: Option<TempDir>,
    leases: Mutex<Vec<Weak<BTreeSet<BlobId>>>>,
}

impl BlobStore {
    pub(crate) fn new(database: Database, temporary: Option<TempDir>) -> Self {
        Self {
            database,
            _temporary: temporary,
            leases: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn scope(
        self: &Arc<Self>,
        referenced: BTreeSet<BlobId>,
        available: BTreeMap<BlobId, Bytes>,
    ) -> Result<Blobs> {
        if let Some(id) = available.keys().find(|id| !referenced.contains(id)) {
            return Err(Error::invalid(format!(
                "available blob {id} is not referenced by the state"
            )));
        }
        for (id, bytes) in &available {
            if BlobId::for_bytes(bytes) != *id {
                return Err(Error::invalid(format!("blob {id} has mismatched bytes")));
            }
        }
        let lease = Arc::new(referenced);
        {
            // Dead entries would otherwise pile up until the next collection,
            // one per commit, for as long as the project stays open.
            let mut leases = self.leases.lock();
            leases.retain(|lease| lease.strong_count() > 0);
            leases.push(Arc::downgrade(&lease));
        }
        Ok(Blobs {
            inner: Arc::new(BlobScope {
                store: self.clone(),
                lease,
                available: Arc::new(available),
            }),
        })
    }

    pub(crate) fn verify_references(&self, ids: &BTreeSet<BlobId>) -> Result<()> {
        for id in ids {
            if !self.database.blob_exists(*id)? {
                return Err(Error::BlobNotFound(*id));
            }
        }
        Ok(())
    }

    /// The bytes this handle owns that the database does not store yet.
    /// `stored` names the saved head's blobs, which no collection removes, so
    /// only the others are looked up: a commit then costs what it changed, not
    /// what the project holds.
    pub(crate) fn missing_writes(
        &self,
        blobs: &Blobs,
        stored: &[BlobId],
    ) -> Result<Vec<(BlobId, Bytes)>> {
        let stored = stored.iter().collect::<HashSet<_>>();
        let mut writes = Vec::new();
        for id in blobs.inner.lease.iter().copied() {
            if stored.contains(&id) || self.database.blob_exists(id)? {
                continue;
            }
            let bytes = blobs
                .inner
                .available
                .get(&id)
                .ok_or(Error::BlobNotFound(id))?;
            writes.push((id, bytes.clone()));
        }
        Ok(writes)
    }

    pub(crate) fn durable_scope(self: &Arc<Self>, ids: BTreeSet<BlobId>) -> Result<Blobs> {
        self.verify_references(&ids)?;
        self.scope(ids, BTreeMap::new())
    }

    #[cfg(test)]
    pub(crate) fn lease_count(&self) -> usize {
        self.leases.lock().len()
    }

    pub(crate) fn database(&self) -> &Database {
        &self.database
    }

    pub(crate) fn collect(&self, saved: BTreeSet<BlobId>) -> Result<(usize, u64)> {
        let mut marked = saved;
        let mut leases = self.leases.lock();
        leases.retain(|lease| {
            let Some(lease) = lease.upgrade() else {
                return false;
            };
            marked.extend(lease.iter().copied());
            true
        });
        drop(leases);
        self.database.reap(&marked.into_iter().collect::<Vec<_>>())
    }
}

struct BlobScope {
    store: Arc<BlobStore>,
    lease: Arc<BTreeSet<BlobId>>,
    available: Arc<BTreeMap<BlobId, Bytes>>,
}

/// The complete blob closure of one immutable state.
#[derive(Clone)]
pub struct Blobs {
    inner: Arc<BlobScope>,
}

impl std::fmt::Debug for Blobs {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Blobs")
            .field("referenced", &self.inner.lease.len())
            .field("available", &self.inner.available.len())
            .finish()
    }
}

impl Blobs {
    #[must_use]
    pub fn contains(&self, id: BlobId) -> bool {
        self.inner.lease.contains(&id)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.lease.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inner.lease.is_empty()
    }

    pub fn ids(&self) -> impl ExactSizeIterator<Item = BlobId> + '_ {
        self.inner.lease.iter().copied()
    }

    pub async fn get(&self, id: BlobId) -> Result<Bytes> {
        if !self.contains(id) {
            return Err(Error::BlobNotFound(id));
        }
        if let Some(bytes) = self.inner.available.get(&id) {
            return Ok(bytes.clone());
        }
        let store = self.inner.store.clone();
        tokio::task::spawn_blocking(move || store.database.read_blob(id).map(Bytes::from))
            .await
            .context("blob read task failed")?
    }

    pub(crate) fn derive(
        &self,
        referenced: BTreeSet<BlobId>,
        available: impl IntoIterator<Item = (BlobId, Bytes)>,
    ) -> Result<Self> {
        let mut contents = self
            .inner
            .available
            .iter()
            .filter(|(id, _)| referenced.contains(id))
            .map(|(id, bytes)| (*id, bytes.clone()))
            .collect::<BTreeMap<_, _>>();
        contents.extend(available);
        self.inner.store.scope(referenced, contents)
    }

    pub(crate) fn belongs_to(&self, store: &Arc<BlobStore>) -> bool {
        Arc::ptr_eq(&self.inner.store, store)
    }
}
