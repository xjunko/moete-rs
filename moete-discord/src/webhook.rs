use std::collections::HashMap;

use once_cell::sync::Lazy;
use serenity::all::{
    CreateAllowedMentions,
    CreateWebhook,
    ExecuteWebhook,
    WebhookType,
};
use tokio::sync::Mutex;
use tracing::error;

use crate::recent::Recent;
use crate::serenity;

// cache
// as much as i like to avoid global state, this is the easiest way to cache webhooks
static CACHE: Lazy<Mutex<HashMap<serenity::ChannelId, serenity::Webhook>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

// messages we resent for someone, with their id and name
static REPOST_AUTHORS: Lazy<Mutex<Recent<(u64, String)>>> =
    Lazy::new(|| Mutex::new(Recent::default()));

// deleted message -> the one we sent in its place
static REPOSTS: Lazy<Mutex<Recent<serenity::MessageId>>> =
    Lazy::new(|| Mutex::new(Recent::default()));

/// call this after resending someone's message, so we know who said it
pub async fn remember_repost(
    original: Option<serenity::MessageId>,
    sent: serenity::MessageId,
    author: &serenity::User,
) {
    let name = author.display_name().to_string();
    REPOST_AUTHORS.lock().await.insert(sent.get(), (author.id.get(), name));
    if let Some(original) = original {
        REPOSTS.lock().await.insert(original.get(), sent);
    }
}

pub async fn repost_author(id: serenity::MessageId) -> Option<(u64, String)> {
    REPOST_AUTHORS.lock().await.get(id.get()).cloned()
}

pub async fn repost_of(id: serenity::MessageId) -> Option<serenity::MessageId> {
    REPOSTS.lock().await.get(id.get()).copied()
}

/// only user pings go through, @everyone and roles are just for show
pub fn safe_mentions() -> CreateAllowedMentions {
    CreateAllowedMentions::new().all_users(true)
}

/// sends as the given user thru our webhook, gives nothing back if it failed
pub async fn send_as_user(
    ctx: &serenity::Context,
    channel_id: serenity::ChannelId,
    user: &serenity::User,
    content: String,
    mentions: CreateAllowedMentions,
) -> Option<serenity::Message> {
    let webhook = get_or_create_webhook(ctx, channel_id).await?;
    let builder = ExecuteWebhook::new()
        .username(user.display_name())
        .avatar_url(user.face())
        .allowed_mentions(mentions)
        .content(content);

    match webhook.execute(ctx, true, builder).await {
        Ok(sent) => sent,
        Err(err) => {
            error!("Failed to execute webhook: {err:?}");
            None
        },
    }
}

async fn get_or_create_webhook(
    ctx: &serenity::Context,
    channel_id: serenity::ChannelId,
) -> Option<serenity::Webhook> {
    // check cache first
    let mut cache = CACHE.lock().await;
    if let Some(cached) = cache.get(&channel_id) {
        return Some(cached.clone());
    }

    let webhook = match channel_id.webhooks(&ctx.http).await {
        Ok(hooks) => {
            // Look for an existing webhook named "Moete" and of type Incoming
            if let Some(existing) = hooks.into_iter().find(|hook| {
                hook.kind == WebhookType::Incoming
                    && hook.name.as_deref() == Some("Moete")
                    && hook.user.as_ref().unwrap().id
                        == ctx.cache.current_user().id
            }) {
                // FIXME: do we really need to do this?
                let webhook_with_token =
                    ctx.http.get_webhook(existing.id).await.ok()?;
                Some(webhook_with_token)
            } else {
                // no matching webhook found, try to create one
                channel_id
                    .create_webhook(
                        &ctx.http,
                        CreateWebhook::new("Moete").audit_log_reason(
                            "Moete requires an incoming webhook named 'Moete' to send messages with custom emotes.",
                        ),
                    )
                    .await
                    .ok()
            }
        },
        Err(_) => {
            // couldn’t list webhooks (no permission) -> try creating one
            channel_id
                .create_webhook(
                    &ctx.http,
                    CreateWebhook::new("Moete").audit_log_reason(
                        "Moete requires an incoming webhook named 'Moete' to send messages with custom emotes.",
                    ),
                )
                .await
                .ok()
        },
    };

    // cache
    if let Some(ref hook) = webhook {
        cache.insert(channel_id, hook.clone());
    }

    webhook
}

/// removes the hidden "thinking" response, since the real one is the webhook
/// message. only call this if nothing else was replied
pub async fn clear_deferred(ctx: moete_core::MoeteContext<'_>) {
    if let poise::Context::Application(app) = ctx {
        app.interaction.delete_response(ctx.http()).await.ok();
    }
}
