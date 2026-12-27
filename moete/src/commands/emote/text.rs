use moete_core::{
    MoeteContext,
    MoeteError,
};
use moete_discord::chat::{
    MAX_LENGTH,
    with_quote,
};
use moete_discord::webhook::{
    clear_deferred,
    remember_repost,
    safe_mentions,
    send_as_user,
};
use serenity::all::CreateMessage;
use tracing::error;

/// Sends a message
async fn send_message(
    ctx: MoeteContext<'_>,
    who: serenity::all::User,
    msg: String,
) -> Result<(), MoeteError> {
    // slash commands need an answer, even if it's not the real one
    ctx.defer_ephemeral().await?;

    let data: &moete_core::State = ctx.data();
    let msg = data.emotes.lock().await.text(&msg);

    if msg.chars().count() > MAX_LENGTH {
        ctx.reply(format!(
            "Message too long, the limit is {} characters.",
            MAX_LENGTH
        ))
        .await?;
        return Ok(());
    }

    let original = match ctx {
        poise::Context::Prefix(prefix_ctx) => Some(prefix_ctx.msg),
        poise::Context::Application(_) => None,
    };
    let msg = with_quote(
        msg,
        original.and_then(|m| m.referenced_message.as_deref()),
        ctx.guild_id(),
    )
    .await;

    let sent = send_as_user(
        ctx.serenity_context(),
        ctx.channel_id(),
        &who,
        msg.clone(),
        safe_mentions(),
    )
    .await;

    if let Some(sent) = sent {
        remember_repost(original.map(|m| m.id), sent.id, &who).await;
    } else {
        // Fallback to normal message if webhook fails
        let fallback = CreateMessage::new()
            .content(format!("{} - {}", msg, ctx.author().display_name()))
            .allowed_mentions(safe_mentions());
        ctx.channel_id().send_message(ctx.http(), fallback).await?;
    }
    clear_deferred(ctx).await;

    // it's out now, safe to delete. files and stickers don't carry over tho
    if let Some(original) = original
        && original.attachments.is_empty()
        && original.sticker_items.is_empty()
        && let Err(e) = original.delete(ctx.http()).await
    {
        error!("Failed to delete message: {:?}", e);
    }

    Ok(())
}

/// Send a message through Moete's emote system.
#[poise::command(
    prefix_command,
    slash_command,
    category = "Emote",
    aliases("txt", "t")
)]
pub async fn text(
    ctx: MoeteContext<'_>,
    #[description = "Text to send"]
    #[rest]
    msg: String,
) -> Result<(), MoeteError> {
    let user = moete_discord::user::get_member_or_user(&ctx).await?;
    send_message(ctx, user, msg).await?;
    Ok(())
}

/// Sends a message as another person through Moete's emote system.
#[poise::command(
    prefix_command,
    slash_command,
    category = "Emote",
    aliases("ta", "ft", "textas")
)]
pub async fn text_as(
    ctx: MoeteContext<'_>,
    #[description = "User to send as"] user: serenity::all::User,
    #[description = "Text to send"]
    #[rest]
    msg: String,
) -> Result<(), MoeteError> {
    send_message(ctx, user, msg).await?;
    Ok(())
}
