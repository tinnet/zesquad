//! Zesquad's pure logic: validating what people type (character names, tags, squad names) and
//! turning Battle.net responses into what the pages show. Nothing here does I/O.

pub mod access;
pub mod account;
pub mod archive;
pub mod armory;
pub mod auctions;
pub mod candles;
pub mod card;
pub mod crafting;
pub mod discord;
pub mod guild;
pub mod history;
pub mod items;
pub mod limit;
pub mod link;
pub mod market;
pub mod name;
pub mod paging;
pub mod pricing;
pub mod recent;
pub mod redirect;
pub mod refresh;
pub mod region;
pub mod render;
pub mod retry;
pub mod roster;
pub mod sales;
pub mod sparkline;
pub mod squad_id;
pub mod tags;
pub mod text;
pub mod theme;
pub mod time_of_day;
pub mod waylaid;

pub use name::{CharacterName, NameError};
pub use region::{Region, RegionError};
pub use text::{MAX_TAG, MAX_TAGS, SquadName, Tag, TextError, parse_tags, split_tags};
