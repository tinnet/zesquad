//! Black-box tests: the real app on a random port with a temporary database, talking to a fake
//! Battle.net in the same process, driven over HTTP the way a browser (or htmx) would.

extern crate app as zesquad;

mod support;

mod accounts;
mod armory;
mod auction_storage;
mod auctions;
mod characters;
mod console;
mod guilds;
mod pages;
mod queries;
mod squads;
