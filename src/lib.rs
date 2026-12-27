//! zesquad: friend squads for WoW: Forever. A squad is a link (a random id) with a name and
//! a list of characters, each with free-form tags; character details come from the Battle.net
//! Armory in the background.

mod app;
pub mod config;
mod console;
pub mod events;
pub mod http;
pub mod jobs;
pub mod links;
pub mod listeners;
pub mod models;
pub mod policies;
pub mod routes;
pub mod services;
pub mod testing;
pub mod version;

pub use app::{configure, create};
