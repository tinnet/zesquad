use laravel::http::StatusCode;
use laravel::http::client;
use laravel::queue::{Attempt, Next, middleware};

/// Stops trying when Discord won't ever take it: the webhook or the message is gone, say.
#[middleware]
pub async fn give_up_when_refused(attempt: &Attempt, next: Next) -> laravel::Result<()> {
    let Err(error) = next.run().await else {
        return Ok(());
    };
    let status = match error.downcast_ref::<client::Error>() {
        Some(client::Error::Status(response)) => Some(response.status()),
        _ => None,
    };
    let is_final = status
        .is_some_and(|status| status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS);
    if !is_final {
        return Err(error);
    }
    attempt.fail(error);

    Ok(())
}
