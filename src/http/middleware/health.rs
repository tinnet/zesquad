use laravel::db;
use laravel::http::{Next, Request, Response, StatusCode, middleware};
use laravel::prelude::*;

/// Answers `/healthz`: 200 while the database can be read, else 503. The framework's own health
/// route doesn't look at the database, and a route of ours would turn away probes that ask by
/// address (see `TrustHosts`), so it goes before both.
#[middleware]
pub async fn answer_health_checks(request: Request, next: Next) -> laravel::Result<Response> {
    if request.path() != "/healthz" {
        return Ok(next.run(request).await);
    }

    Ok(match db::query!("SELECT 1").statement().await {
        Ok(_) => "ok".into_response(),
        Err(error) => {
            tracing::error!(%error, "the database can't be read");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    })
}
