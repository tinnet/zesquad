use laravel::config::Config;
use laravel::prelude::*;
use laravel::schedule::{self, Schedule};

use crate::config::auctions::Auctions;
use crate::config::services::BattleNet;
use crate::services::{armory, auctions, guild_sync};

/// Queues what's due. A lock left by a crash holds a task up for ten minutes at most.
#[schedule::tasks]
fn schedule(schedule: &mut Schedule, config: &Config) {
    if config.section::<BattleNet>().is_enabled() {
        schedule
            .call(armory::queue_due)
            .name("refresh-characters")
            .every_minute()
            .without_overlapping_for(10.minutes());
        schedule
            .call(guild_sync::queue_due)
            .name("refresh-guilds")
            .every_minute()
            .without_overlapping_for(10.minutes());

        if config.section::<Auctions>().enabled {
            schedule
                .call(auctions::queue_due)
                .name("follow-auctions")
                .every_minute()
                .without_overlapping_for(10.minutes());
        }
    }

    // Kept for a week to look into.
    schedule.command("queue:flush --hours=168").daily();
}
