use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

use anyhow::{Context as _, Result, ensure};
use koharu_scene::{EntityId, Snapshot};
use tokio::task::JoinSet;
use tracing::Instrument as _;

use crate::{
    Committed, Committer, ErrorKind, PipelineError, Progress, ProgressSink, Report, Request,
    RunStatus, Stage, StageOutput, StopToken,
    images::ImageCache,
    progress,
    resources::ResourceMonitor,
    scheduler::Scheduler,
    scope::NormalizedScope,
    stage_runner::{StageCompletion, StageJob, StageOutcome, StageRunner},
    stages::StageInput,
};

pub(crate) struct Execution<'a> {
    runner: Arc<StageRunner>,
    resources: Arc<ResourceMonitor>,
    committer: &'a mut dyn Committer,
    stop: StopToken,
    progress: Option<ProgressSink>,
    scope: NormalizedScope,
    scheduler: Scheduler,
    scene: Snapshot,
    images: BTreeMap<EntityId, Arc<ImageCache>>,
    busy_stages: BTreeSet<Stage>,
    /// How often a page's stage was run again because an edit took its place.
    reruns: BTreeMap<(EntityId, Stage), u8>,
    completed: usize,
    failure: Option<PipelineError>,
    base: koharu_scene::Revision,
    started: Instant,
    inpainting_mask: Option<crate::InpaintingMask>,
    ocr_mask: Option<crate::OcrMask>,
}

impl<'a> Execution<'a> {
    pub(crate) fn new(
        runner: Arc<StageRunner>,
        resources: Arc<ResourceMonitor>,
        snapshot: Snapshot,
        request: Request,
        committer: &'a mut dyn Committer,
    ) -> std::result::Result<Self, PipelineError> {
        let started = Instant::now();
        let base = snapshot.revision();
        let stages = request
            .operation
            .stages()
            .map_err(|error| PipelineError::new(ErrorKind::InvalidInput, None, error))?;
        let scope = NormalizedScope::new(&snapshot, &request.scope, &stages)
            .map_err(|error| PipelineError::new(ErrorKind::InvalidInput, None, error))?;
        let pages = scope.pages().to_vec();
        if let Some(mask) = request.inpainting_mask.as_ref()
            && (!pages.contains(&mask.page) || !stages.contains(&Stage::Inpainting))
        {
            return Err(PipelineError::new(
                ErrorKind::InvalidInput,
                Some(Stage::Inpainting),
                anyhow::anyhow!("the inpainting mask page is outside the inpainting scope"),
            ));
        }
        if let Some(mask) = request.ocr_mask.as_ref()
            && (!pages.contains(&mask.page) || !stages.contains(&Stage::Ocr))
        {
            return Err(PipelineError::new(
                ErrorKind::InvalidInput,
                Some(Stage::Ocr),
                anyhow::anyhow!("the OCR mask page is outside the OCR scope"),
            ));
        }
        progress::emit(
            request.progress.as_ref(),
            Progress::Started {
                pages: pages.clone(),
                stages: stages.clone(),
            },
        );

        Ok(Self {
            runner,
            resources,
            committer,
            stop: request.stop,
            progress: request.progress,
            scope,
            scheduler: Scheduler::new(&pages, &stages),
            scene: snapshot,
            images: BTreeMap::new(),
            busy_stages: BTreeSet::new(),
            reruns: BTreeMap::new(),
            completed: 0,
            failure: None,
            base,
            started,
            inpainting_mask: request.inpainting_mask,
            ocr_mask: request.ocr_mask,
        })
    }

    pub(crate) async fn run(mut self) -> std::result::Result<Report, PipelineError> {
        if self.stopped() {
            return Ok(self.report(RunStatus::Stopped));
        }

        self.resources.start();
        self.resources.wait_for_sample().await;

        let runner = self.runner.clone();
        // Stages run as tasks of their own, so a stop is heard while one blocks
        // its thread; dropping the set cancels them. Commits are never cancelled.
        let mut running = JoinSet::new();
        loop {
            while let Some(job) = self.take_ready_job() {
                let runner = runner.clone();
                running.spawn(async move { runner.run(job).await }.in_current_span());
            }

            let completion = tokio::select! {
                biased;
                () = self.stop.cancelled() => break,
                completion = running.join_next() => completion,
            };
            let Some(completion) = completion else {
                break;
            };
            // Only a panic fails a task here: none is aborted while joined.
            let completion =
                completion.unwrap_or_else(|error| std::panic::resume_unwind(error.into_panic()));
            self.busy_stages.remove(&completion.stage);
            if self.stopped() || self.failure.is_some() {
                continue;
            }
            let page = completion.page;
            if let Err(error) = self.apply_completion(completion).await {
                // The job's activity names the page its work failed on
                // (upstream 0.84.0).
                self.failure = Some(error.with_page(self.page_label(page)));
            }
        }

        self.finalize()
    }

    fn take_ready_job(&mut self) -> Option<StageJob> {
        if self.stopped() || self.failure.is_some() {
            return None;
        }
        let (page, stage) = loop {
            let (page, stage) = self.scheduler.start_next(&self.busy_stages)?;
            if self.scene.page(page).is_ok() {
                break (page, stage);
            }
            // Deleted while the run was going.
            self.drop_page(page);
        };
        self.busy_stages.insert(stage);
        let images = self
            .images
            .entry(page)
            .or_insert_with(|| Arc::new(ImageCache::default()))
            .clone();
        Some(StageJob::new(
            stage,
            StageInput::new(
                self.scene.clone(),
                page,
                self.scope.entities(),
                self.scope.region(page),
                images,
                self.inpainting_mask
                    .as_ref()
                    .filter(|mask| stage == Stage::Inpainting && mask.page == page)
                    .cloned(),
            )
            .with_ocr_mask(
                self.ocr_mask
                    .as_ref()
                    .filter(|mask| stage == Stage::Ocr && mask.page == page)
                    .cloned(),
            ),
            self.stop.clone(),
            self.progress.clone(),
        ))
    }

    async fn apply_completion(
        &mut self,
        completion: StageCompletion,
    ) -> std::result::Result<(), PipelineError> {
        let StageCompletion {
            page,
            stage,
            model,
            elapsed,
            outcome,
        } = completion;
        match outcome? {
            StageOutcome::Stopped => {}
            StageOutcome::Skipped => {
                self.mark_complete(page, stage);
                progress::emit(self.progress.as_ref(), Progress::Skipped { page, stage });
            }
            StageOutcome::Failed(error) => {
                tracing::warn!(%page, %stage, %error, "the page failed; the run continues past it");
                self.mark_complete(page, stage);
                progress::emit(
                    self.progress.as_ref(),
                    Progress::Failed { page, stage, error },
                );
            }
            StageOutcome::Patch(patch) => {
                match self.commit_patch(page, stage, patch).await? {
                    None => return Ok(()),
                    Some(true) => {}
                    Some(false) => {
                        self.superseded(page, stage);
                        return Ok(());
                    }
                }
                self.mark_complete(page, stage);
                progress::emit(
                    self.progress.as_ref(),
                    Progress::Finished {
                        page,
                        stage,
                        model,
                        elapsed,
                    },
                );
            }
        }
        Ok(())
    }

    /// Commits a stage's output: `None` if a stop came first, `Some(false)` if an
    /// edit made meanwhile took its place.
    async fn commit_patch(
        &mut self,
        page: EntityId,
        stage: Stage,
        patch: koharu_scene::Patch,
    ) -> std::result::Result<Option<bool>, PipelineError> {
        let patch = patch.with_label(format!("Pipeline {stage} for page {page}"));
        if self.stopped() {
            return Ok(None);
        }

        let committed = self
            .committer
            .commit(StageOutput { page, stage, patch })
            .await
            .with_context(|| format!("failed to commit {stage} output for page {page}"))
            .map_err(|error| PipelineError::new(ErrorKind::Commit, Some(stage), error))?;
        let (next, applied) = match committed {
            Committed::Applied(next) => (next, true),
            Committed::Superseded(next) => (next, false),
        };
        validate_commit(&self.scene, &next, applied)
            .map_err(|error| PipelineError::new(ErrorKind::Commit, Some(stage), error))?;
        self.scene = next;
        Ok(Some(applied))
    }

    /// An edit replaced what a stage read. It runs again on the edited page, which
    /// keeps the edit, unless the page is gone or keeps changing.
    fn superseded(&mut self, page: EntityId, stage: Stage) {
        const RERUNS: u8 = 3;
        if self.scene.page(page).is_err() {
            self.drop_page(page);
            return;
        }
        let reruns = self.reruns.entry((page, stage)).or_default();
        if *reruns < RERUNS {
            *reruns += 1;
            self.scheduler.requeue(page, stage);
        } else {
            tracing::warn!(%page, %stage, "the page kept changing; its stage was left out");
            self.mark_complete(page, stage);
            progress::emit(self.progress.as_ref(), Progress::Skipped { page, stage });
        }
    }

    /// Leaves out everything still to do for a page that no longer exists.
    fn drop_page(&mut self, page: EntityId) {
        self.images.remove(&page);
        for stage in self.scheduler.drop_page(page) {
            self.completed += 1;
            progress::emit(self.progress.as_ref(), Progress::Skipped { page, stage });
        }
    }

    fn mark_complete(&mut self, page: EntityId, stage: Stage) {
        // Pages waiting for translation can pile up without bound, so their
        // decoded images go now; translation decodes its own again.
        if self.scheduler.complete_stage(page, stage) {
            self.images.remove(&page);
        }
        self.completed += 1;
    }

    fn stopped(&self) -> bool {
        self.stop.stopped()
    }

    /// The page's label, for an error that names it; the page's id stands in
    /// when the scene holds no label for it.
    fn page_label(&self, page: EntityId) -> Option<String> {
        Some(
            self.scene
                .component::<koharu_scene::Page>(page)
                .ok()
                .flatten()
                .map(|page| page.label)
                .unwrap_or_else(|| page.to_string()),
        )
    }

    fn finalize(mut self) -> std::result::Result<Report, PipelineError> {
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        if !self.stopped() && self.completed != self.scheduler.total() {
            return Err(PipelineError::new(
                ErrorKind::InvalidOutput,
                None,
                anyhow::anyhow!(
                    "pipeline scheduler stopped after {} of {} work items",
                    self.completed,
                    self.scheduler.total()
                ),
            ));
        }
        let status = if self.stopped() {
            RunStatus::Stopped
        } else {
            RunStatus::Completed
        };
        Ok(self.report(status))
    }

    fn report(&self, status: RunStatus) -> Report {
        Report {
            status,
            base: self.base,
            final_revision: self.scene.revision(),
            completed: self.completed,
            total: self.scheduler.total(),
            elapsed: self.started.elapsed(),
        }
    }
}

fn validate_commit(previous: &Snapshot, next: &Snapshot, applied: bool) -> Result<()> {
    ensure!(
        previous.project_id() == next.project_id(),
        "committer returned a snapshot from another project"
    );
    ensure!(
        !applied || next.revision() > previous.revision(),
        "committer did not advance the scene revision"
    );
    Ok(())
}
