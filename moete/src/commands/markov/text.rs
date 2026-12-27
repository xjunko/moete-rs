use std::sync::Arc;

use moete_core::{
    MoeteContext,
    MoeteError,
};
use moete_discord::webhook::clear_deferred;
use poise::CreateReply;
use rand::Rng;
use serenity::all::{
    ChannelId,
    Message,
    UserId,
};
use sqlx::postgres;
use tracing::info;

use super::llm::{
    self,
    Outcome,
};
use super::prompt::Target;
use super::{
    PERSONAS,
    persona_index,
    post_as,
};
use crate::serenity;

const OPTIMAL_AMOUNT_MESSAGES: usize = 1 << 16;

async fn load_data(
    id: u64,
    database: &Arc<postgres::PgPool>,
) -> Option<String> {
    info!("Loading data for user {}", id);

    if let Ok(user_data) =
        moete_infra::services::markov::get_user(database, id.try_into().ok()?)
            .await
        && let Some(data) = user_data
    {
        info!("Loaded {} messages for user {}", data.messages.len(), id);
        return Some(
            data.messages
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }

    None
}

pub fn get_user_id_from_index(index: i32) -> Option<u64> {
    if index <= 0 || index > PERSONAS.len() as i32 {
        return None;
    }

    Some(PERSONAS[index as usize - 1].0)
}

pub async fn generate(
    picked: i32,
    starter: Option<String>,
    database: &Arc<postgres::PgPool>,
) -> Option<(Option<String>, u64)> {
    if picked <= 0 || picked > PERSONAS.len() as i32 {
        return None;
    }

    let outer = std::time::Instant::now();
    let user_id = get_user_id_from_index(picked)?;
    let result: Option<String> = {
        // load data
        let start = std::time::Instant::now();
        let data = load_data(user_id, database).await?;
        if data.is_empty() {
            return None;
        }

        info!("Loaded data in {:?}", start.elapsed());

        // build model
        let start = std::time::Instant::now();
        let text = marukov::Text::new(data);
        info!("Built model in {:?}", start.elapsed());

        // generate text
        let start = std::time::Instant::now();
        let mut rng = rand::rng();
        let options = marukov::TextOptions {
            tries: 999,
            min_words: rng.random_range(0..10),
            max_words: rng.random_range(50..100),
            ..Default::default()
        };

        let res = if let Some(starter) = starter {
            // HACK: the user might think that the starter is multiple words.
            // so we just take the last word as the actual starter.
            // if failed, we fallback to normal generation.
            let (others, last_word) = {
                let mut parts = starter.split_whitespace();
                let last = parts.next_back()?.to_string();
                let rest = parts.collect::<Vec<_>>().join(" ");
                (rest, last)
            };

            info!("Using starter word: {}", last_word);

            if let Some(generated) =
                text.generate_with_start(&last_word, options.clone())
            {
                Some(format!("{} {}", others, generated))
            } else {
                text.generate(options)
            }
        } else {
            text.generate(options)
        };

        info!("Generated text in {:?}", start.elapsed());

        std::mem::drop(text);
        std::mem::drop(rng);

        res
    };

    info!("Total time: {:?}", outer.elapsed());

    // text generation uses a lot of memory, trim the memory here.
    moete_core::memory::trim_memory();

    Some((result, user_id))
}

/// generates and posts as the persona, for when the LLM isn't available
pub async fn post_generated(
    ctx: &serenity::Context,
    database: &Arc<postgres::PgPool>,
    channel_id: ChannelId,
    persona_id: u64,
    starter: Option<String>,
    replied: Option<&Message>,
) {
    if let Some(picked) = persona_index(persona_id)
        && let Some((Some(content), _)) =
            generate(picked, starter, database).await
    {
        let guild_id = replied.and_then(|m| m.guild_id);
        let content =
            moete_discord::chat::with_quote(content, replied, guild_id).await;
        let mentions = moete_discord::webhook::safe_mentions();
        post_as(ctx, channel_id, persona_id, content, mentions).await;
    }
}

/// Generates a random text based on the user's messages.
#[allow(clippy::collapsible_if)]
#[poise::command(
    prefix_command,
    slash_command,
    category = "Markov",
    aliases("deep")
)]
pub async fn markov(
    ctx: MoeteContext<'_>,
    #[description = "User to generate text for"] picked: Option<i32>,
    #[description = "Starting text"]
    #[rest]
    starter: Option<String>,
) -> Result<(), MoeteError> {
    let state: &moete_core::State = ctx.data();

    if let Some(picked) = picked
        && let Some(user_id) = get_user_id_from_index(picked)
    {
        // skip if the user is not in the guild
        let is_missing = ctx.guild().is_some_and(|guild| {
            !guild.members.contains_key(&UserId::new(user_id))
        });
        if is_missing {
            // quietly ignore
            ctx.defer_ephemeral().await?;
            clear_deferred(ctx).await;
            return Ok(());
        }
    }

    if let Some(database) = state.database.as_ref()
        && let Some(guild_id) = ctx.guild_id()
    {
        let configuration = moete_infra::services::configuration::get(
            database,
            guild_id.into(),
        )
        .await?;

        if !configuration.server.allow_markov_generation.value {
            ctx.reply("Markov generation is disabled on this server.").await?;
            return Ok(());
        }

        if let Some(picked) = picked
            && let Some(user_id) = get_user_id_from_index(picked)
        {
            // slash commands need an answer, even if it's not the real one
            ctx.defer_ephemeral().await?;

            let before = match ctx {
                poise::Context::Prefix(prefix) => Some(prefix.msg.id),
                poise::Context::Application(_) => None,
            };
            let target = match starter.as_deref() {
                Some(text) => {
                    Target::Starter { author: ctx.author(), text, before }
                },
                None => Target::Latest { before },
            };

            // attempt to reply with our own LLM impl
            let outcome = llm::respond(
                ctx.serenity_context(),
                state,
                ctx.channel_id(),
                user_id,
                target,
            )
            .await;
            if outcome == Outcome::Sent {
                clear_deferred(ctx).await;
                return Ok(());
            }
        }

        // welp, LLM doesn't work somehow, let's just use markov.
        if let Some(picked) = picked
            && let Some((content, user_id)) =
                generate(picked, starter, database).await
        {
            // handle empty content
            let content = content.unwrap_or(
                "Generation failed, must've been insufficient data."
                    .to_string(),
            );

            post_as(
                ctx.serenity_context(),
                ctx.channel_id(),
                user_id,
                content,
                moete_discord::webhook::safe_mentions(),
            )
            .await;
            clear_deferred(ctx).await;
        } else {
            // Show everyone's stats on error.
            let mut available_users = Vec::new();

            {
                available_users.push(format!(
                    "{:<3} {:<20} | {:>7}%",
                    "ID", "Name", "Cmp"
                ));
            }

            let cache = Arc::clone(&ctx.serenity_context().cache);
            for (n, (id, _)) in PERSONAS.iter().enumerate() {
                // Filter out if the user is not in the guild.
                if let Some(guild) = ctx.guild()
                    && !guild.members.contains_key(&UserId::new(*id))
                {
                    continue;
                }

                // Get user count
                let count = if let Some(database) = state.database.as_ref() {
                    match moete_infra::services::markov::get_user_count(
                        database, *id as i64,
                    )
                    .await
                    {
                        Ok(Some(c)) => c,
                        _ => 0,
                    }
                } else {
                    0
                };

                // Gets user from discord cache
                if let Some(user) = cache.user(*id) {
                    available_users.push(format!(
                        "{:<3} {:<20} | {:>7.2}%",
                        n + 1,
                        user.name,
                        (count as f64 / OPTIMAL_AMOUNT_MESSAGES as f64) * 100.0
                    ));
                } else {
                    available_users.push(format!(
                        "{:<3} {:<20} | {:>7.2}%",
                        n + 1,
                        id,
                        (count as f64 / OPTIMAL_AMOUNT_MESSAGES as f64) * 100.0
                    ));
                }
            }

            let embed = moete_discord::embed::create_embed()
                .title("Markovify | Main")
                .field(
                    "",
                    format!("```{}```", available_users.join("\n")),
                    true,
                );
            ctx.send(CreateReply::default().embed(embed).reply(true)).await?;
        }
    }

    Ok(())
}
