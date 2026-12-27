use std::sync::{Arc, OnceLock};
use std::time::Duration;

use laravel::db::{self, Builder, col, values};
use laravel::session::{Identity, SessionStore, Write};
use laravel::time::{SignedDuration, Timestamp};
use serde_json::{Map, Value};

/// How far off a session's `last_activity` may be. They last 30 days.
const PRECISION: SignedDuration = SignedDuration::from_hours(1);

/// Keeps sessions in the `sessions` table as the framework's `database` driver does, but writes
/// one only when something in it changed. That driver writes on every request, if only which page
/// it was for: most of the work of showing a page to someone logged in. We don't keep that page,
/// as forms go back to their `Referer`.
pub struct Sessions;

/// A session as this request found it.
#[derive(Clone)]
struct Found {
    payload: String,
    last_activity: Timestamp,
}

/// Remembers what [`Sessions::read`] found until the request's end.
#[laravel::once]
async fn found() -> Arc<OnceLock<Found>> {
    Arc::default()
}

fn sessions() -> Builder {
    db::table("sessions")
}

fn idle_since(lifetime: Duration) -> Timestamp {
    laravel::now()
        .timestamp()
        .checked_sub(lifetime)
        .unwrap_or(Timestamp::MIN)
}

/// The session's data without the page last opened.
fn without_page(payload: &str) -> laravel::Result<String> {
    let mut data: Map<String, Value> = serde_json::from_str(payload)?;
    data.remove("_previous");

    Ok(serde_json::to_string(&data)?)
}

impl SessionStore for Sessions {
    async fn read(&self, id: &str, lifetime: Duration) -> laravel::Result<Option<String>> {
        let row: Option<(String, Timestamp)> = sessions()
            .filter(col("id").eq(id) & col("last_activity").ge(idle_since(lifetime)))
            .select([col("payload"), col("last_activity")])
            .first()
            .await?;
        let Some((payload, last_activity)) = row else {
            return Ok(None);
        };
        let session = Found {
            payload: payload.clone(),
            last_activity,
        };
        let _ = found().await.set(session);

        Ok(Some(payload))
    }

    async fn write(
        &self,
        id: &str,
        payload: String,
        _: Duration,
        identity: &Identity,
        write: Write,
    ) -> laravel::Result<()> {
        let payload = without_page(&payload)?;
        let now = laravel::now().timestamp();
        let is_kept = write == Write::Existing
            && found().await.get().is_some_and(|found| {
                found.payload == payload && now.duration_since(found.last_activity) < PRECISION
            });
        if is_kept {
            return Ok(());
        }

        let row = values! {
            user_id: identity.user_id().and_then(Value::as_i64),
            ip_address: identity.ip_address().map(|ip| ip.to_string()),
            user_agent: identity.user_agent(),
            payload: payload,
            last_activity: now,
        };
        match write {
            // Only while it's there: a log-out meanwhile must hold.
            Write::Existing => sessions().filter(col("id").eq(id)).update(row).await?,
            Write::New => {
                let columns = [
                    "user_id",
                    "ip_address",
                    "user_agent",
                    "payload",
                    "last_activity",
                ];
                sessions()
                    .upsert(row.set("id", id), ["id"], columns)
                    .await?
            }
        };

        Ok(())
    }

    async fn destroy(&self, id: &str) -> laravel::Result<()> {
        sessions().filter(col("id").eq(id)).delete().await.map(drop)
    }

    async fn collect_garbage(&self, lifetime: Duration) -> laravel::Result<()> {
        sessions()
            .filter(col("last_activity").lt(idle_since(lifetime)))
            .delete()
            .await
            .map(drop)
    }
}
