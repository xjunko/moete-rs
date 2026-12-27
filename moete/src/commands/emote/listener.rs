use moete_core::MoeteError;
use moete_core::regexes::{
    RE_EMOTE_CLEAN,
    RE_EMOTE_TYPED,
};
use serenity::all::{
    CreateMessage,
    ExecuteWebhook,
};
use tracing::{
    debug,
    error,
};

use crate::serenity;

pub async fn on_message(
    ctx: &serenity::Context,
    message: &serenity::Message,
    data: &moete_core::State,
) -> Result<(), MoeteError> {
    if let Some(guild_id) = message.guild_id
        && let Some(database) = data.database.as_ref()
    {
        let configuration = moete_infra::services::configuration::get(
            database,
            guild_id.into(),
        )
        .await?;

        if !configuration.server.allow_emote_fix.value {
            return Ok(());
        }
    }

    if data.config.flag.debug && message.author.id != data.config.discord.owner
    {
        debug!("Message received: {:?}", message);
        return Ok(());
    }

    // Ignore bot message
    if message.author.bot {
        return Ok(());
    }

    let mut found_emote = false;
    let mut words: Vec<String> =
        message.content.split_whitespace().map(|s| s.to_string()).collect();

    for word in &mut words {
        if RE_EMOTE_TYPED.is_match(word) {
            let clean = RE_EMOTE_CLEAN.replace_all(word, "").into_owned();
            if let Some(emote) = data.emotes.lock().await.get(&clean) {
                *word = emote.to_string();
                found_emote = true;
            }
        }
    }

    if found_emote {
        let user = message.author.clone();
        let converted: String = words.join(" ");

        // Failing to delete message is not a big deal
        if let Err(err) = message.delete(&ctx.http).await {
            error!("Failed to delete message: {err:?}");
        }

        // Try to send thru webhook, if failed, send thru text
        if let Some(webhook) = moete_discord::webhook::get_or_create_webhook(
            ctx,
            message.channel_id,
        )
        .await
        {
            if let Err(err) = webhook
                .execute(
                    &ctx.http,
                    true,
                    ExecuteWebhook::new()
                        .allowed_mentions(
                            moete_discord::webhook::safe_mentions(),
                        )
                        .content(converted.clone())
                        .username(user.display_name())
                        .avatar_url(user.face()),
                )
                .await
            {
                error!("Failed to execute webhook: {err:?}");
            } else {
                return Ok(());
            }
        }

        // Webhook failed, fallback to normal message
        if let Err(err) = message
            .channel_id
            .send_message(
                &ctx.http,
                CreateMessage::new()
                    .content(format!(
                        "{} - {}",
                        converted.clone(),
                        user.display_name()
                    ))
                    .allowed_mentions(moete_discord::webhook::safe_mentions()),
            )
            .await
        {
            error!("Failed to send message: {err:?}");
        }
    }

    Ok(())
}
