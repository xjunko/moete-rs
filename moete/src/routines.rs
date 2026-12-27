use std::sync::Arc;
use std::time::Duration;

use once_cell::sync::Lazy;
use rand::rngs::StdRng;
use rand::{
    Rng,
    SeedableRng,
};
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tokio::time::sleep;
use tracing::warn;

use crate::{
    commands,
    serenity,
};

pub async fn status_rotate(
    ctx: Arc<serenity::Context>,
    config: Arc<moete_core::Config>,
) {
    let mut rng = StdRng::from_seed([0; 32]);
    let status = config.get_status();

    loop {
        let i: usize = rng.random_range(0..status.len());
        let (activity, name) =
            status[i].split_once('|').unwrap_or(("W", "the world"));
        let activity_data = match activity {
            "W" => serenity::gateway::ActivityData::watching(name),
            "L" => serenity::gateway::ActivityData::listening(name),
            "P" => serenity::gateway::ActivityData::playing(name),
            _ => serenity::gateway::ActivityData::playing(name),
        };
        ctx.set_activity(Some(activity_data));
        sleep(Duration::from_secs(60 * 5)).await; // n minutes
    }
}

pub async fn memory_trim() {
    loop {
        moete_core::memory::trim_memory();
        sleep(Duration::from_secs(30)).await;
    }
}
pub async fn ping_status(config: Arc<moete_core::Config>) {
    let ping_url = &config.discord.ping_url.trim();
    if ping_url.is_empty() {
        warn!("Ping URL empty, skipping.");
        return;
    }

    let client = reqwest::Client::new();
    loop {
        // a stuck one would stop all the pings after it
        let ping = client.get(*ping_url).timeout(Duration::from_secs(10));
        ping.send().await.ok();
        sleep(Duration::from_secs(30)).await;
    }
}

// all of them, dropping it stops them
static TASKS: Lazy<Mutex<JoinSet<()>>> =
    Lazy::new(|| Mutex::new(JoinSet::new()));

pub async fn start(ctx: Arc<serenity::Context>, state: moete_core::State) {
    let mut tasks = TASKS.lock().await;

    // discord can give us a new session anytime, and the old tasks are stuck
    // with the dead one
    *tasks = JoinSet::new();

    tasks.spawn(status_rotate(ctx.clone(), state.config.clone()));
    tasks.spawn(ping_status(state.config.clone()));
    tasks.spawn(memory_trim());
    tasks.spawn(commands::emote::refresh(ctx.clone(), state.clone()));
    tasks.spawn(commands::pakb::banner_rotate(
        ctx.clone(),
        state.config.clone(),
    ));
}
