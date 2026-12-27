//! Drives the app with requests, the way a browser (or htmx) would, while the services it calls
//! are faked.

extern crate app as zesquad;

mod support;

mod accounts;
mod armory;
mod auctions;
mod characters;
mod console;
mod guilds;
mod pages;
mod queries;
mod queue;
mod serving;
mod squads;
