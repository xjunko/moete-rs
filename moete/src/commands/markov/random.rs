use std::collections::HashMap;

use ::serenity::all::GetMessages;
use moete_core::MoeteError;
use once_cell::sync::Lazy;
use rand::seq::{
    IndexedRandom,
    SliceRandom,
};
use rand::{
    random,
    rng,
};
use serenity::all::{
    ChannelId,
    ExecuteWebhook,
};
use tokio::sync::Mutex;

use super::PERSONAS;
use super::text::generate;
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

    if random::<f32>() < RATE
        && let Some(guild_id) = message.guild_id
        && let Some(database) = data.database.as_ref()
    {
        let mut avail_members = Vec::new();

        // check if any of our whitelisted member are in this server.
        for member in guild_id.members(ctx.http.clone(), None, None).await? {
            if PERSONAS.iter().any(|(id, _)| *id == u64::from(member.user.id)) {
                avail_members.push(member.user.id);
            }
        }

        // no available members, skip.
        if avail_members.is_empty() {
            return Ok(());
        }

        // pick any recent messages and use that to seed the generation.
        // also somewhat expensive on the API side, we might get rate limited here.
        let seed_word = if let Ok(mut recent_messages) = message
            .channel_id
            .messages(
                ctx.http.clone(),
                GetMessages::new().before(message.id).limit(25),
            )
            .await
        {
            let mut rng = rand::rng();
            recent_messages.shuffle(&mut rng);

            recent_messages
                .into_iter()
                .find(|m| !m.author.bot && !m.content.is_empty())
                .and_then(|m| {
                    let words: Vec<&str> =
                        m.content.split_whitespace().collect();
                    words.choose(&mut rng).map(|s| s.to_string())
                })
        } else {
            None
        };

        // start generating based on the available members.
        let target_member = {
            let mut rng = rng();
            avail_members
                .choose(&mut rng)
                .unwrap_or(avail_members.first().unwrap()) // the unwraps are safe due to the is_empty check above.
        };

        //  try the llm first, else use markov.
        if super::persona_name(target_member.get()).is_some() {
            let history = moete_discord::chat::recent_history_until(
                ctx,
                message.channel_id,
                message,
            )
            .await;
            let channel =
                moete_discord::chat::channel_name_for(ctx, message.channel_id);
            if let Some(lines) = super::llm::ask(
                &data.config.services.llm_url,
                &data.config.services.llm_api_key,
                target_member.get(),
                &channel,
                &history,
            )
            .await
            {
                super::llm::send_reply(
                    ctx,
                    message.channel_id,
                    target_member.get(),
                    Some(message),
                    lines,
                )
                .await?;
                return Ok(());
            }
        }

        let picked_option = PERSONAS
            .iter()
            .position(|(id, _)| *id == target_member.get())
            .map(|idx| idx as i32 + 1); // offset by one since generate uses 1-based index.

        // honestly, should never happen, but you'll never know.
        let Some(picked_option) = picked_option else {
            return Ok(());
        };

        // safe to assume we can generate now.
        if let Some((content, _)) =
            generate(picked_option, seed_word, database).await
            && let Some(content) = content
            && let Ok(user) = target_member.to_user(ctx.http.clone()).await
            && let Some(webhook) =
                moete_discord::webhook::get_or_create_webhook(
                    ctx,
                    message.channel_id,
                )
                .await
        {
            let _ = webhook
                .execute(
                    ctx,
                    true,
                    ExecuteWebhook::new()
                        .allowed_mentions(
                            moete_discord::webhook::safe_mentions(),
                        )
                        .username(user.display_name())
                        .avatar_url(user.face())
                        .content(content),
                )
                .await;
        }
    }

    Ok(())
}
