//! What the feature tests share.

pub mod auctions;
pub mod db;

mod app;
mod html;
mod login;
mod services;

pub use laravel::testing::prelude::*;
pub use laravel::testing::{TestRequest, TestResponse};
pub use zesquad_core::Region;

pub use app::*;
pub use html::*;
pub use login::*;
pub use services::*;
