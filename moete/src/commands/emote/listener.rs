use moete_core::MoeteError;
use moete_core::regexes::RE_EMOTE_TYPED;
use moete_discord::chat::{
    MAX_LENGTH,
    with_quote,
};
use moete_discord::webhook::{
    remember_repost,
    safe_mentions,
    send_as_user,
};
use serenity::all::CreateMessage;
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

    // can't carry these over, so leave the message alone
    if !message.attachments.is_empty() || !message.sticker_items.is_empty() {
        return Ok(());
    }

    // most messages don't have any, so don't bother locking for those
    if !RE_EMOTE_TYPED.is_match(&message.content) {
        return Ok(());
    }

    let converted = data.emotes.lock().await.replace_typed(&message.content);
    let Some(converted) = converted else { return Ok(()) };
    if converted.chars().count() > MAX_LENGTH {
        return Ok(());
    }

    let converted = with_quote(
        converted,
        message.referenced_message.as_deref(),
        message.guild_id,
    )
    .await;

    // only delete the original once the new one is actually out
    if send_converted(ctx, message, converted).await
        && let Err(err) = message.delete(&ctx.http).await
    {
        error!("Failed to delete message: {err:?}");
    }

    Ok(())
}

/// sends thru webhook, else as a normal message. returns true if any went out
async fn send_converted(
    ctx: &serenity::Context,
    message: &serenity::Message,
    converted: String,
) -> bool {
    let user = &message.author;

    if let Some(sent) = send_as_user(
        ctx,
        message.channel_id,
        user,
        converted.clone(),
        safe_mentions(),
    )
    .await
    {
        remember_repost(Some(message.id), sent.id, user).await;
        return true;
    }

    // webhook failed, fallback to normal message
    match message
        .channel_id
        .send_message(
            &ctx.http,
            CreateMessage::new()
                .content(format!("{} - {}", converted, user.display_name()))
                .allowed_mentions(safe_mentions()),
        )
        .await
    {
        Ok(_) => true,
        Err(err) => {
            error!("Failed to send message: {err:?}");
            false
        },
    }
}
