use std::collections::HashMap;

use moete_core::MoeteError;
use moete_discord::chat::{
    clean,
    recent_history,
};
use once_cell::sync::Lazy;
use rand::seq::{
    IndexedRandom,
    SliceRandom,
};
use rand::{
    random,
    rng,
};
use serenity::all::ChannelId;
use tokio::sync::Mutex;
use tracing::error;

use super::llm::{
    self,
    Outcome,
};
use super::persona_name;
use super::prompt::Target;
use super::text::post_generated;
use crate::serenity;

const RATE: f32 = 0.05; // 5% 
const PER_MESSAGE: i32 = 30; // seems reasonable.
static CHANNEL_COUNTER: Lazy<Mutex<HashMap<ChannelId, i32>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Generates a random message whenever possible.
/// Loosely based on the old impl:
/// https://github.com/xjunko/moete/blob/main/moete/commands/other/markov.py#L452
pub async fn on_message(
    ctx: &serenity::Context,
    message: &serenity::Message,
    data: &moete_core::State,
) -> Result<(), MoeteError> {
    if message.author.bot {
        return Ok(());
    }

    // we only run the stuff below if we pass the rate check.
    {
        let mut counts = CHANNEL_COUNTER.lock().await;
        let counter = counts.entry(message.channel_id).or_insert(0);
        *counter += 1;

        if *counter < PER_MESSAGE {
            return Ok(());
        }
        *counter = 0; // reset after hitting the threshold.
    }

    if random::<f32>() < RATE {
        // this can take a while, don't make the other listeners wait for it
        let (ctx, message, data) = (ctx.clone(), message.clone(), data.clone());
        tokio::spawn(async move {
            if let Err(err) = chime_in(&ctx, &message, &data).await {
                error!("Failed to send a random message: {err:?}");
            }
        });
    }

    Ok(())
}

/// picks a random word from the recent messages to start with.
async fn pick_seed_word(
    ctx: &serenity::Context,
    message: &serenity::Message,
) -> Option<String> {
    let mut recent =
        recent_history(ctx, message.channel_id, Some(message.id), 25).await;
    let mut rng = rng();
    recent.shuffle(&mut rng);

    let seed =
        recent.iter().find(|m| !m.author.bot && !m.content.is_empty())?;
    let words: Vec<&str> = seed.content.split_whitespace().collect();
    words.choose(&mut rng).map(|s| s.to_string())
}

/// answers the message as a random persona from this server.
async fn chime_in(
    ctx: &serenity::Context,
    message: &serenity::Message,
    data: &moete_core::State,
) -> Result<(), MoeteError> {
    let Some(guild_id) = message.guild_id else { return Ok(()) };
    let Some(database) = data.database.as_ref() else { return Ok(()) };

    // don't bother with commands, links and such.
    if clean(&message.content, 300).is_none() {
        return Ok(());
    }

    // check if any of our whitelisted member are in this server.
    let personas: Vec<u64> = guild_id
        .members(ctx.http.clone(), None, None)
        .await?
        .iter()
        .map(|member| member.user.id.get())
        .filter(|id| persona_name(*id).is_some())
        .collect();
    let Some(persona) = personas.choose(&mut rng()).copied() else {
        return Ok(());
    };

    //  try the llm first, else use markov.
    let channel_id = message.channel_id;
    let target = Target::Message(message);
    let outcome = llm::respond(ctx, data, channel_id, persona, target).await;
    if outcome == Outcome::Failed {
        let seed = pick_seed_word(ctx, message).await;
        post_generated(ctx, database, channel_id, persona, seed, None).await;
    }

    Ok(())
}
