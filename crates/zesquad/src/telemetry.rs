//! Traces to an OpenTelemetry collector (Honeycomb, Grafana, a local Jaeger), configured with the
//! standard `OTEL_*` environment variables and off unless `OTEL_EXPORTER_OTLP_ENDPOINT` (or
//! `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`) is set. For Honeycomb:
//!
//! ```sh
//! OTEL_EXPORTER_OTLP_ENDPOINT=https://api.honeycomb.io   # api.eu1.honeycomb.io for EU teams
//! OTEL_EXPORTER_OTLP_HEADERS=x-honeycomb-team=<ingest key>
//! ```
//!
//! Spans are what's exported: each request (named by route, never the URI) and each piece of
//! background work, with the database calls made in them and the events logged inside, such as
//! slow statements. A database call made outside any span (the background loops checking
//! whether anything is due) isn't exported: on its own it would be a trace every minute that
//! says nothing. Events logged outside any span only go to the log.

use std::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing::Subscriber;
use tracing_subscriber::Layer;
use tracing_subscriber::filter::DynFilterFn;
use tracing_subscriber::layer::Filter;
use tracing_subscriber::registry::LookupSpan;

/// Where the database calls' spans come from.
const DB_TARGET: &str = "zesquad::db";

/// What's exported: everything but database calls' spans made outside any other exported span.
/// A database span whose parent was left out is left out too.
#[must_use]
pub fn part_of_something<S>() -> impl Filter<S>
where
    S: Subscriber + for<'span> LookupSpan<'span>,
{
    DynFilterFn::new(|meta, cx| {
        !(meta.is_span() && meta.target() == DB_TARGET && cx.lookup_current().is_none())
    })
}

/// How long sending the last traces may hold up a stop (see `LAST_REQUESTS` in the crate root).
const LAST_TRACES: Duration = Duration::from_secs(1);

/// Exports spans while it lives; [`Exporter::shutdown`] sends what's still queued.
pub struct Exporter {
    provider: SdkTracerProvider,
}

impl Exporter {
    /// The exporter configured by the environment, if any.
    ///
    /// # Errors
    ///
    /// When the `OTEL_*` variables don't make a working exporter.
    pub fn from_env() -> anyhow::Result<Option<Self>> {
        let configured = [
            "OTEL_EXPORTER_OTLP_ENDPOINT",
            "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        ]
        .iter()
        .any(|v| std::env::var_os(v).is_some_and(|s| !s.is_empty()));
        if !configured {
            return Ok(None);
        }
        let exporter = opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .build()?;
        let resource = Resource::builder()
            .with_service_name("zesquad")
            .with_attribute(KeyValue::new("service.version", crate::version::short()))
            .build();
        let provider = SdkTracerProvider::builder()
            .with_batch_exporter(exporter)
            .with_resource(resource)
            .build();
        Ok(Some(Self { provider }))
    }

    /// The `tracing` layer that hands spans to this exporter, all but database calls made
    /// outside any other span.
    #[must_use]
    pub fn layer<S>(&self) -> impl Layer<S> + use<S>
    where
        S: Subscriber + for<'span> LookupSpan<'span>,
    {
        tracing_opentelemetry::layer()
            .with_tracer(self.provider.tracer("zesquad"))
            .with_filter(part_of_something())
    }

    /// Sends the spans still queued, for at most [`LAST_TRACES`], and stops.
    pub fn shutdown(self) {
        if let Err(e) = self.provider.shutdown_with_timeout(LAST_TRACES) {
            eprintln!("zesquad: exporting the last traces: {e}");
        }
    }
}
