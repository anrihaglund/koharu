use std::{collections::BTreeMap, path::Path, sync::Arc};

use bytes::Bytes;

use crate::{
    Change, Error, Patch, ProjectId, Result, Snapshot,
    patch::{Operation, apply_operations},
    state::{State, StoredState},
};

/// How many revisions stay undoable. Each one leases the blobs it could
/// restore, so without a limit a long session of brush strokes keeps one
/// page-sized image per stroke in the file until the project is closed.
const MAX_UNDOABLE: usize = 256;

/// The history is cut back to [`MAX_UNDOABLE`] only once it is this much
/// longer, so the collection that follows runs once per batch of commits
/// instead of after every one.
const TRIM_BATCH: usize = 64;

struct HistoryEntry {
    inverse: Arc<[Operation]>,
    // A revision's inverse may restore blobs that the current state no longer
    // references. Retain their lease for as long as that revision is undoable.
    _blobs: koharu_storage::Blobs,
}

/// One open project and its in-memory undo history.
///
/// Every successful commit publishes a complete scene snapshot. Undo commands
/// are retained only for the lifetime of this session; they are UI history, not
/// part of the durable project format.
pub struct Session {
    storage: koharu_storage::Session,
    current: Snapshot,
    history: BTreeMap<crate::Revision, HistoryEntry>,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Session")
            .field("project", &self.project_id())
            .field("revision", &self.current.revision())
            .field("undoable", &self.history.len())
            .finish_non_exhaustive()
    }
}

impl Session {
    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display()))]
    pub async fn create(path: impl AsRef<Path>) -> Result<Self> {
        let document = koharu_storage::DocumentId::new();
        let state = State::empty(document);
        let storage = koharu_storage::Session::create(
            path,
            document,
            Bytes::from(encode_checkpoint(&state)?),
        )
        .await?;
        Self::assemble(storage, state).await
    }

    #[tracing::instrument(level = "info", skip_all, fields(path = %path.as_ref().display()))]
    pub async fn open(path: impl AsRef<Path>) -> Result<Self> {
        let storage = koharu_storage::Session::open(path).await?;
        Self::recover(storage).await
    }

    pub async fn memory() -> Result<Self> {
        let document = koharu_storage::DocumentId::new();
        let state = State::empty(document);
        let storage =
            koharu_storage::Session::memory(document, Bytes::from(encode_checkpoint(&state)?))
                .await?;
        Self::assemble(storage, state).await
    }

    #[must_use]
    pub fn project_id(&self) -> ProjectId {
        ProjectId(self.current.state.document)
    }

    #[must_use]
    pub fn snapshot(&self) -> Snapshot {
        self.current.clone()
    }

    #[tracing::instrument(level = "info", skip_all, fields(project = %self.project_id(), base = %patch.base_revision))]
    pub async fn commit(&mut self, patch: Patch) -> Result<Commit> {
        self.apply(patch, true).await
    }

    /// Commits without keeping a way back, for how a project is looked at rather than
    /// what it holds, such as which layers are shown. Earlier revisions stay undoable:
    /// history ignores visibility.
    #[tracing::instrument(level = "info", skip_all, fields(project = %self.project_id(), base = %patch.base_revision))]
    pub async fn commit_unrecorded(&mut self, patch: Patch) -> Result<Commit> {
        self.apply(patch, false).await
    }

    async fn apply(&mut self, patch: Patch, record: bool) -> Result<Commit> {
        if patch.project != self.current.state.document {
            return Err(Error::invalid("patch belongs to another project"));
        }
        if patch.base_revision != self.current.revision()
            || !Arc::ptr_eq(&patch.base_state, &self.current.state)
        {
            return Err(Error::Storage(koharu_storage::Error::RevisionConflict {
                current: self.current.revision(),
                proposed: patch.base_revision,
            }));
        }
        if patch.is_empty() {
            return Ok(Commit {
                revision: self.current.revision(),
                changes: Change::empty(self.current.revision()),
                snapshot: self.current.clone(),
            });
        }

        let next_revision = self
            .current
            .revision()
            .next()
            .ok_or_else(|| Error::invalid("project revision overflow"))?;
        let mut state = (*patch.state).clone();
        state.revision = next_revision;
        let proposed = self.current.storage.update(
            next_revision,
            Bytes::from(encode_checkpoint(&state)?),
            state.referenced_blobs(),
            patch.attachments.iter().cloned(),
        )?;
        let stored = self.storage.save(&proposed).await?;

        if record {
            let inverse = patch
                .operations
                .iter()
                .rev()
                .map(Operation::reversed)
                .collect::<Vec<_>>();
            self.history.insert(
                next_revision,
                HistoryEntry {
                    inverse: inverse.into(),
                    _blobs: self.current.storage.blobs().clone(),
                },
            );
        }

        let state = Arc::new(state);
        let snapshot = Snapshot::new(state, stored)?;
        let changes =
            Change::from_operations(patch.base_revision, next_revision, &patch.operations);
        self.current = snapshot.clone();
        self.trim_history().await;
        Ok(Commit {
            revision: next_revision,
            changes,
            snapshot,
        })
    }

    pub async fn undo(&mut self, revision: crate::Revision) -> Result<Commit> {
        self.undo_many([revision]).await
    }

    #[tracing::instrument(level = "info", skip_all)]
    pub async fn undo_many(
        &mut self,
        revisions: impl IntoIterator<Item = crate::Revision>,
    ) -> Result<Commit> {
        let mut revisions = revisions.into_iter().collect::<Vec<_>>();
        revisions.sort_unstable_by(|left, right| right.cmp(left));
        revisions.dedup();
        if revisions.is_empty() {
            return Err(Error::invalid("undo requires at least one revision"));
        }
        let mut operations = Vec::new();
        for revision in &revisions {
            let entry = self.history.get(revision).ok_or_else(|| {
                Error::invalid(format!(
                    "revision {revision} is not undoable in this session"
                ))
            })?;
            operations.extend(entry.inverse.iter().cloned());
        }
        let state = apply_operations(&self.current.state, &operations)?;
        let label: Arc<str> = if revisions.len() == 1 {
            format!("Undo revision {}", revisions[0]).into()
        } else {
            format!("Undo {} revisions", revisions.len()).into()
        };
        let patch = Patch::new(
            &self.current,
            state,
            Vec::new(),
            operations,
            Vec::new(),
            Some(label),
        )?;
        self.commit(patch).await
    }

    /// A project-level setting stored in the `.khr` beside the scene; it is
    /// not part of the scene's revisions or undo history.
    pub async fn meta(&self, key: &str) -> Result<Option<String>> {
        self.storage.meta(key).await.map_err(Into::into)
    }

    pub async fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.storage.set_meta(key, value).await.map_err(Into::into)
    }

    /// The oldest revision that can still be undone, or `None` when nothing
    /// can. Revisions below it fell out of the history.
    #[must_use]
    pub fn oldest_undoable(&self) -> Option<crate::Revision> {
        self.history.keys().next().copied()
    }

    /// Forgets the oldest revisions once the history has outgrown its limit,
    /// then deletes the blobs only they could restore. The file is not
    /// compacted: the emptied pages take the next saves, and closing the
    /// session compacts. Collecting is best effort, as it only costs space.
    async fn trim_history(&mut self) {
        if self.history.len() <= MAX_UNDOABLE + TRIM_BATCH {
            return;
        }
        while self.history.len() > MAX_UNDOABLE {
            self.history.pop_first();
        }
        if let Err(error) = self.storage.collect_garbage_in_place().await {
            tracing::warn!(%error, "garbage collection after trimming the undo history failed");
        }
    }

    pub async fn collect_garbage(&self) -> Result<koharu_storage::GcReport> {
        self.storage.collect_garbage().await.map_err(Into::into)
    }

    /// Ends the session: forgets the undo history, then collects garbage and
    /// compacts the file.
    ///
    /// Every undoable revision leases the blobs it could restore, so while the
    /// session is open nothing an edit has superseded can be collected. The
    /// history never outlives the session, so closing is where those blobs
    /// become garbage and the file shrinks back to what the scene references.
    pub async fn close(mut self) -> Result<koharu_storage::GcReport> {
        self.history.clear();
        self.collect_garbage().await
    }

    async fn assemble(storage: koharu_storage::Session, state: State) -> Result<Self> {
        let stored = storage.load().await?;
        let current = Snapshot::new(Arc::new(state), stored)?;
        Ok(Self {
            storage,
            current,
            history: BTreeMap::new(),
        })
    }

    async fn recover(storage: koharu_storage::Session) -> Result<Self> {
        let stored = storage.load().await?;
        let checkpoint: StoredState = revision::from_slice(stored.payload())?;
        let state = State::from_checkpoint(stored.document_id(), stored.revision(), checkpoint)?;
        state.validate()?;
        let current = Snapshot::new(Arc::new(state), stored)?;
        Ok(Self {
            storage,
            current,
            history: BTreeMap::new(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub revision: crate::Revision,
    pub changes: Change,
    pub snapshot: Snapshot,
}

fn encode_checkpoint(state: &State) -> Result<Vec<u8>> {
    revision::to_vec(&state.to_checkpoint()).map_err(Into::into)
}
