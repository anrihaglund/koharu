use std::sync::{Arc, atomic::AtomicUsize};

use anyhow::{Context as _, Result};
use arc_swap::ArcSwap;
use koharu_config::Config;
use koharu_scene::Snapshot;

use crate::{
    Committer, PipelineConfig, PipelineError, Report, Request, ResourceSnapshot, cache,
    execution::Execution, resources::ResourceMonitor, stage_runner::StageRunner,
};

#[derive(Clone)]
pub struct Pipeline {
    current: Arc<ArcSwap<StageRunner>>,
    resources: Arc<ResourceMonitor>,
    execution: Arc<tokio::sync::Mutex<()>>,
    runs: Arc<AtomicUsize>,
    device: koharu_ml::Device,
}

impl Pipeline {
    pub fn load(device: koharu_ml::Device) -> Result<Self> {
        Self::from_config(
            PipelineConfig::load()?,
            koharu_translator::ProvidersConfig::load()?,
            device,
        )
    }

    #[tracing::instrument(skip_all)]
    pub fn from_config(
        config: Config<PipelineConfig>,
        providers: Config<koharu_translator::ProvidersConfig>,
        device: koharu_ml::Device,
    ) -> Result<Self> {
        let translator = koharu_translator::Translator::from_config(providers)?;
        let resources = ResourceMonitor::new(&device);
        let runner = {
            let value = config.read()?;
            StageRunner::new(&value, translator.clone(), &device, resources.clone())?
        };
        let current = Arc::new(ArcSwap::from_pointee(runner));
        let execution = Arc::new(tokio::sync::Mutex::new(()));
        let watched = current.clone();
        let watched_execution = execution.clone();
        let watched_resources = resources.clone();
        let watched_device = device.clone();
        let _watcher = tokio::runtime::Handle::try_current()
            .context("pipeline requires a Tokio runtime")?
            .spawn(async move {
                let mut changes = config.subscribe();
                while changes.changed().await.is_ok() {
                    let runner = config.read().and_then(|value| {
                        StageRunner::new(
                            &value,
                            translator.clone(),
                            &watched_device,
                            watched_resources.clone(),
                        )
                    });
                    match runner {
                        Ok(runner) => {
                            // The replaced runner's models free here, unless a
                            // run holds it: that run empties the cache when it
                            // ends.
                            drop(watched.swap(Arc::new(runner)));
                            if let Ok(_idle) = watched_execution.try_lock() {
                                cache::empty(&watched_device).await;
                            }
                        }
                        Err(error) => tracing::error!(%error, "failed to reload pipeline"),
                    }
                }
            });
        Ok(Self {
            current,
            resources,
            execution,
            runs: Arc::new(AtomicUsize::new(0)),
            device,
        })
    }

    pub fn subscribe_resources(&self) -> tokio::sync::watch::Receiver<ResourceSnapshot> {
        self.resources.start();
        self.resources.subscribe()
    }

    /// Generates the `mask`ed pixels of `image` with the inpainting model, outside
    /// any page run. Waits for a run in progress.
    #[tracing::instrument(skip_all)]
    pub async fn complete_image(
        &self,
        image: image::RgbImage,
        mask: image::GrayImage,
    ) -> anyhow::Result<image::RgbImage> {
        let run = cache::Run::begin(&self.runs);
        let _execution = self.execution.lock().await;
        let result = self.current.load_full().complete(image, mask).await;
        if run.is_last() {
            cache::empty(&self.device).await;
        }
        result
    }

    #[tracing::instrument(skip_all)]
    pub async fn execute(
        &self,
        snapshot: Snapshot,
        request: Request,
        committer: &mut dyn Committer,
    ) -> std::result::Result<Report, PipelineError> {
        let run = cache::Run::begin(&self.runs);
        // A stop is heard while waiting too. The run then ends without doing
        // any work, so it needs no turn.
        let stop = request.stop.clone();
        let _execution = tokio::select! {
            turn = self.execution.lock() => Some(turn),
            () = stop.cancelled() => None,
        };
        let execution = Execution::new(
            self.current.load_full(),
            self.resources.clone(),
            snapshot,
            request,
            committer,
        )?;
        let result = execution.run().await;
        // The models the run replaced or unloaded are gone by now; the next
        // run, if one waits, would only fill the cache again.
        if run.is_last() {
            cache::empty(&self.device).await;
        }
        result
    }
}
