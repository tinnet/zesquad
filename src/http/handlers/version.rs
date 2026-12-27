use laravel::prelude::*;
use serde_json::{Value, json};

use crate::version;

pub async fn show() -> Json<Value> {
    Json(json!({ "version": version::short() }))
}
