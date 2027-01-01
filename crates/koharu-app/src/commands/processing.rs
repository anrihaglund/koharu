use std::{collections::HashMap, fmt, sync::Arc};

use anyhow::{Context as _, Result};
use koharu_pipeline::{Committed, Committer, Progress, RunStatus, StageOutput, StopToken};
use koharu_scene::Revision;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use specta::Type;
use tauri::{AppHandle, Manager as _, State, ipc::Channel};
use tauri_runtime_cef::CefRuntime;
use uuid::Uuid;

use super::{ChannelExt as _, Error, canvas::CanvasChannel, project::CurrentProject};
use koharu_desktop::Desktop;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize, Type)]
#[serde(transparent)]
pub struct JobId(Uuid);

impl JobId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }
}

impl Default for JobId {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Clone, Debug, Serialize, Type)]
pub struct Job {
    pub id: JobId,
    pub state: JobState,
    #[specta(type = f64)]
    pub completed: usize,
    #[specta(type = f64)]
    pub total: usize,
    pub page: Option<koharu_scene::EntityId>,
    pub stage: Option<koharu_pipeline::Stage>,
    pub model: Option<String>,
    /// Why the run itself ended early.
    pub error: Option<String>,
    /// The pages the run went past because their work failed.
    pub failures: Vec<PageFailure>,
    /// The stages at work, side by side, in the order they started.
    #[serde(skip)]
    running: Vec<(koharu_scene::EntityId, koharu_pipeline::Stage, String)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Type)]
pub struct PageFailure {
    pub page: koharu_scene::EntityId,
    pub stage: koharu_pipeline::Stage,
    pub error: String,
}

impl Job {
    /// Takes in a report of the run's progress; false when it changes nothing here.
    fn record(&mut self, event: Progress) -> bool {
        let ended = match event {
            Progress::Started { pages, stages } => {
                self.completed = 0;
                self.total = pages.len().saturating_mul(stages.len());
                self.running.clear();
                (None, None, None)
            }
            Progress::Loading { page, stage, model } => {
                self.end(page, stage);
                self.running.push((page, stage, model));
                (None, None, None)
            }
            Progress::Finished {
                page, stage, model, ..
            } => {
                self.advance();
                self.end(page, stage);
                (Some(page), Some(stage), Some(model))
            }
            Progress::Skipped { page, stage } => {
                self.advance();
                self.end(page, stage);
                (Some(page), Some(stage), None)
            }
            Progress::Failed { page, stage, error } => {
                self.advance();
                self.end(page, stage);
                self.failures.push(PageFailure { page, stage, error });
                (Some(page), Some(stage), None)
            }
            Progress::Running { .. } => return false,
        };
        // A stage still at work is shown rather than one that has just ended,
        // whose name would otherwise stay up until the other one ends.
        (self.page, self.stage, self.model) = match self.running.last() {
            Some((page, stage, model)) => (Some(*page), Some(*stage), Some(model.clone())),
            None => ended,
        };
        true
    }

    fn end(&mut self, page: koharu_scene::EntityId, stage: koharu_pipeline::Stage) {
        self.running.retain(|(running_page, running_stage, _)| {
            (*running_page, *running_stage) != (page, stage)
        });
    }

    fn advance(&mut self) {
        self.completed = self.completed.saturating_add(1).min(self.total);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Finished,
    Failed,
    Stopped,
}

#[derive(Default)]
pub(crate) struct Processing {
    pub(crate) stops: Mutex<HashMap<JobId, StopToken>>,
    pub(crate) jobs: Mutex<HashMap<JobId, Job>>,
    /// Signalled once a job that left `stops` has had its last state sent.
    ended: tokio::sync::Notify,
    pub(crate) inpainting_mask: Mutex<Option<koharu_pipeline::InpaintingMask>>,
    pub(crate) ocr_mask: Mutex<Option<koharu_pipeline::OcrMask>>,
}

#[derive(Default)]
pub(crate) struct JobChannel {
    pub(crate) channel: Mutex<Option<Channel<Job>>>,
}

impl Processing {
    /// Returns once the job has ended and committed what it made.
    pub(super) async fn wait_for(&self, job: JobId) {
        loop {
            let ended = self.ended.notified();
            tokio::pin!(ended);
            // Listen before looking, so an end between the two is not missed.
            ended.as_mut().enable();
            if !self.stops.lock().contains_key(&job) {
                return;
            }
            ended.await;
        }
    }

    /// Stops and forgets every job: what they were working on is going away.
    /// Their own ends are then no longer heard, so they are reported as stopped
    /// here, or the interface would show them running for good.
    pub(crate) fn cancel_all(&self, channel: &JobChannel) {
        let mut stops = self.stops.lock();
        for stop in stops.values() {
            stop.stop();
        }
        stops.clear();
        drop(stops);
        for (_, mut job) in self.jobs.lock().drain() {
            job.state = JobState::Stopped;
            job.failures.clear();
            channel.channel.publish(job);
        }
        self.ended.notify_waiters();
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub(crate) async fn process(
    handle: AppHandle<CefRuntime>,
    scope: koharu_pipeline::Scope,
    operation: koharu_pipeline::Operation,
    project: State<'_, CurrentProject>,
    processing: State<'_, Processing>,
    job_channel: State<'_, JobChannel>,
) -> std::result::Result<JobId, Error> {
    let (job, _) = start(
        handle,
        scope,
        operation,
        None,
        project,
        processing,
        job_channel,
    )
    .await?;
    Ok(job)
}

/// [`process`], with what the job commits added to the undo step that holds `undo_step`
/// instead of making steps of its own. The token tells a caller that waits for the job
/// whether it was stopped.
pub(super) async fn start(
    handle: AppHandle<CefRuntime>,
    scope: koharu_pipeline::Scope,
    operation: koharu_pipeline::Operation,
    undo_step: Option<Revision>,
    project: State<'_, CurrentProject>,
    processing: State<'_, Processing>,
    job_channel: State<'_, JobChannel>,
) -> std::result::Result<(JobId, StopToken), Error> {
    // Masks belong to the one request that follows them: take them first, so a refused or
    // failed start can never leave one behind for a later job.
    let inpainting_mask = processing.inpainting_mask.lock().take();
    let ocr_mask = processing.ocr_mask.lock().take();
    let snapshot = project
        .project
        .lock()
        .await
        .as_ref()
        .context("no project is open")?
        .snapshot();
    let id = JobId::new();
    let stop = StopToken::default();
    {
        let mut stops = processing.stops.lock();
        if !stops.is_empty() {
            return Err(anyhow::anyhow!("another process is already running").into());
        }
        stops.insert(id, stop.clone());
    }
    let job = Job {
        id,
        state: JobState::Running,
        completed: 0,
        total: 0,
        page: None,
        stage: None,
        model: None,
        error: None,
        failures: Vec::new(),
        running: Vec::new(),
    };
    processing.jobs.lock().insert(id, job.clone());
    job_channel.channel.publish(job);

    let pipeline = handle.state::<koharu_pipeline::Pipeline>().inner().clone();
    let task_handle = handle.clone();
    let stopped = stop.clone();
    drop(tokio::spawn(async move {
        let progress_handle = task_handle.clone();
        let mut request = koharu_pipeline::Request {
            operation,
            scope,
            stop: stop.clone(),
            progress: None,
            inpainting_mask,
            ocr_mask,
        };
        request.progress = Some(Arc::new(move |event| {
            let job = {
                let processing = progress_handle.state::<Processing>();
                let mut jobs = processing.jobs.lock();
                jobs.get_mut(&id)
                    .and_then(|job| job.record(event).then(|| job.clone()))
            };
            if let Some(job) = job {
                progress_handle.state::<JobChannel>().channel.publish(job);
            }
        }));

        struct PipelineCommitter {
            handle: AppHandle<CefRuntime>,
            stop: StopToken,
            undo_step: Option<Revision>,
        }

        #[async_trait::async_trait]
        impl Committer for PipelineCommitter {
            async fn commit(&mut self, output: StageOutput) -> Result<Committed> {
                let (commit, page) = {
                    let projects = self.handle.state::<CurrentProject>();
                    let mut projects = projects.project.lock().await;
                    let project = projects.as_mut().context("no project is open")?;
                    // Closing a project stops its jobs before taking it away, so a
                    // job that gets this far can't write into the next one.
                    if self.stop.stopped() {
                        return Ok(Committed::Superseded(project.snapshot()));
                    }
                    let Some(commit) = project.commit_rebased(output.patch).await? else {
                        return Ok(Committed::Superseded(project.snapshot()));
                    };
                    match self.undo_step {
                        Some(first) => project.record_into(first, &commit),
                        None => project.record_commit(&commit),
                    }
                    let page = project.active_page();
                    (commit, page)
                };
                let snapshot = commit.snapshot.clone();
                let desktop = self.handle.state::<Desktop>();
                desktop.synchronize(&commit.snapshot, page, &commit).await?;
                let canvas = desktop.canvas_state();
                self.handle.state::<CanvasChannel>().channel.publish(canvas);
                Ok(Committed::Applied(snapshot))
            }
        }

        let mut committer = PipelineCommitter {
            handle: task_handle.clone(),
            stop: stop.clone(),
            undo_step,
        };
        let result = pipeline.execute(snapshot, request, &mut committer).await;
        let (stopped, error) = match result {
            Ok(report) => (report.status == RunStatus::Stopped, None),
            Err(error) => {
                tracing::error!(stage = ?error.stage, %error, "processing failed");
                (false, Some(format!("{error:#}")))
            }
        };
        task_handle.state::<Processing>().stops.lock().remove(&id);
        let job = task_handle
            .state::<Processing>()
            .jobs
            .lock()
            .remove(&id)
            .map(|mut job| {
                job.state = if stopped {
                    JobState::Stopped
                } else if error.is_some() {
                    JobState::Failed
                } else {
                    JobState::Finished
                };
                job.error = error;
                job
            });
        if let Some(job) = job {
            task_handle.state::<JobChannel>().channel.publish(job);
        }
        // Only now, so a waiting command returns after the job's last state is sent.
        task_handle.state::<Processing>().ended.notify_waiters();
    }));
    Ok((id, stopped))
}

#[tauri::command]
pub(crate) async fn stop_job(
    job: JobId,
    processing: State<'_, Processing>,
) -> std::result::Result<(), Error> {
    let stops = processing.stops.lock();
    let stop = stops
        .get(&job)
        .with_context(|| format!("job {job} is not running"))?;
    stop.stop();
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_waiter_wakes_when_its_job_is_cancelled() {
        let processing = Arc::new(Processing::default());
        let job = JobId::new();
        let stop = StopToken::default();
        processing.stops.lock().insert(job, stop.clone());
        let waiting = tokio::spawn({
            let processing = Arc::clone(&processing);
            async move { processing.wait_for(job).await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());

        processing.cancel_all(&JobChannel::default());
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("the waiter wakes")
            .expect("the waiter doesn't panic");
        assert!(stop.stopped());
    }

    struct NoCommits;

    #[async_trait::async_trait]
    impl Committer for NoCommits {
        async fn commit(&mut self, _output: StageOutput) -> Result<Committed> {
            anyhow::bail!("a failed page has nothing to commit")
        }
    }

    #[tokio::test]
    async fn a_failed_page_reaches_the_job_and_the_run_goes_on() {
        let mut session = koharu_scene::Session::memory().await.unwrap();
        let mut pages = Vec::new();
        let patch = session
            .snapshot()
            .patch(|edit| {
                for label in ["one", "two"] {
                    let page = edit.add_page(
                        koharu_scene::PageDraft::new(label, 1.0, 1.0),
                        koharu_scene::At::End,
                    )?;
                    let content = edit.add_text_content(page, koharu_scene::At::End)?;
                    edit.set(
                        content,
                        &koharu_scene::SourceText {
                            text: koharu_scene::Authored::user("source".to_owned()),
                            language: None,
                        },
                    )?;
                    edit.add_text_layer(
                        page,
                        koharu_scene::At::End,
                        content,
                        &koharu_scene::TextLayout {
                            origin: koharu_scene::Origin::User,
                            kind: koharu_scene::TextLayoutKind::Paragraph,
                            angle_degrees: None,
                        },
                    )?;
                    pages.push(page);
                }
                Ok(())
            })
            .unwrap();
        session.commit(patch).await.unwrap();

        // No model is picked by default, so no page can be translated.
        let pipeline = koharu_pipeline::Pipeline::from_config(
            koharu_config::Config::memory(koharu_pipeline::PipelineConfig::default()),
            koharu_config::Config::memory(koharu_translator::ProvidersConfig::default()),
            koharu_ml::Device::cpu(),
        )
        .unwrap();
        let job = Arc::new(Mutex::new(Job {
            id: JobId::new(),
            state: JobState::Running,
            completed: 0,
            total: 0,
            page: None,
            stage: None,
            model: None,
            error: None,
            failures: Vec::new(),
            running: Vec::new(),
        }));
        let recorded = Arc::clone(&job);
        let report = pipeline
            .execute(
                session.snapshot(),
                koharu_pipeline::Request {
                    operation: koharu_pipeline::Operation::Only {
                        stage: koharu_pipeline::Stage::Translation,
                    },
                    progress: Some(Arc::new(move |event| {
                        recorded.lock().record(event);
                    })),
                    ..Default::default()
                },
                &mut NoCommits,
            )
            .await
            .unwrap();

        assert_eq!(report.status, RunStatus::Completed);
        let job = job.lock();
        assert_eq!((job.completed, job.total), (2, 2));
        assert_eq!(
            job.failures
                .iter()
                .map(|failure| failure.page)
                .collect::<Vec<_>>(),
            pages
        );
        for failure in &job.failures {
            assert!(failure.error.contains("pick one"), "{}", failure.error);
        }
    }

    #[test]
    fn a_stage_still_at_work_is_shown_over_one_that_ended() {
        use koharu_pipeline::Stage;

        let page = koharu_scene::EntityId::new();
        let mut job = Job {
            id: JobId::new(),
            state: JobState::Running,
            completed: 0,
            total: 2,
            page: None,
            stage: None,
            model: None,
            error: None,
            failures: Vec::new(),
            running: Vec::new(),
        };
        for stage in [Stage::Inpainting, Stage::Translation] {
            job.record(Progress::Loading {
                page,
                stage,
                model: stage.to_string(),
            });
        }
        job.record(Progress::Finished {
            page,
            stage: Stage::Inpainting,
            model: "inpainting".to_owned(),
            elapsed: Duration::ZERO,
        });
        assert_eq!(job.stage, Some(Stage::Translation));
        assert_eq!(job.completed, 1);
    }
}
