use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;

use crate::Stage;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RunStatus {
    Completed,
    Stopped,
}

#[derive(Debug)]
pub struct Report {
    pub status: RunStatus,
    pub base: koharu_scene::Revision,
    pub final_revision: koharu_scene::Revision,
    pub completed: usize,
    pub total: usize,
    pub elapsed: Duration,
}

#[derive(Debug)]
pub struct StageOutput {
    pub page: koharu_scene::EntityId,
    pub stage: Stage,
    pub patch: koharu_scene::Patch,
}

/// What became of a stage's output.
#[derive(Debug)]
pub enum Committed {
    /// It is part of the project, which now reads as the snapshot.
    Applied(koharu_scene::Snapshot),
    /// An edit made while the stage ran took its place. The snapshot is the project
    /// as that edit left it, so the stage can run again on it.
    Superseded(koharu_scene::Snapshot),
}

#[async_trait]
pub trait Committer: Send {
    /// Rebases the output onto the project as it stands and commits it there. The
    /// output was made from an older snapshot, which other stages and the user may
    /// have changed since.
    async fn commit(&mut self, output: StageOutput) -> Result<Committed>;
}
