use sentry::{
    ClientOptions, IntoDsn,
    integrations::tracing::{BreadcrumbLayer, ErrorLayer, SpanLayer},
};
use tracing::Level;
use tracing_subscriber::{
    Layer as _,
    filter::{LevelFilter, filter_fn},
    registry::LookupSpan,
};

pub fn initialize() -> sentry::ClientInitGuard {
    let mut options = ClientOptions::new()
        .maybe_release(sentry::release_name!())
        .send_default_pii(true)
        .sample_rate(0.1)
        .auto_session_tracking(true);
    options.dsn = option_env!("SENTRY_DSN")
        .into_dsn()
        .expect("invalid SENTRY_DSN environment variable");
    sentry::init(options)
}

pub fn tracing_layer<S>() -> impl tracing_subscriber::Layer<S>
where
    S: tracing::Subscriber + for<'span> LookupSpan<'span>,
{
    // The same selection the deprecated combined layer made by default: INFO and above
    // become spans, WARN and INFO events become breadcrumbs, and ERROR events become
    // Sentry events.
    SpanLayer::new()
        .with_filter(LevelFilter::INFO)
        .and_then(BreadcrumbLayer::new().with_filter(filter_fn(|metadata| {
            matches!(*metadata.level(), Level::WARN | Level::INFO)
        })))
        .and_then(ErrorLayer::new().with_filter(LevelFilter::ERROR))
}
