use ::serenity::builder::GetMessages;
use ::serenity::model::channel::Message;
use ::serenity::model::id::MessageId;
use moete_core::regexes::{
    RE_COMMAND,
    RE_EMOJI,
    RE_MENTION,
    RE_URL,
};
use serenity::model::id::{
    ChannelId,
    GuildId,
};

use crate::serenity;

/// discord's message limit
pub const MAX_LENGTH: usize = 2000;

/// Strips the quote prefix from a message, if it exists.
pub fn strip_quote(text: &str) -> &str {
    if text.starts_with("-# ↪") {
        text.split_once('\n').map(|(_, rest)| rest).unwrap_or("")
    } else {
        text
    }
}

/// makes the fake reply header, `strip_quote` has to match this
pub fn quote_header(message: &Message, guild_id: Option<GuildId>) -> String {
    let content = strip_quote(&message.content);
    let snippet: String = clean(content, 300)
        .unwrap_or_else(|| {
            RE_MENTION.replace_all(content, "@someone").into_owned()
        })
        .replace('\n', " ")
        .chars()
        .take(60)
        .collect();

    // replied messages don't carry a guild id, so the caller has to give it
    format!(
        "-# ↪ [**{}**]({}): {}",
        message.author.name,
        message.id.link(message.channel_id, guild_id),
        snippet
    )
}

/// webhooks can't reply, so fake it with a header. skipped if it doesn't fit
pub fn with_quote(
    content: String,
    replied: Option<&Message>,
    guild_id: Option<GuildId>,
) -> String {
    let Some(replied) = replied else { return content };

    let quoted = format!("{}\n{}", quote_header(replied, guild_id), content);
    if quoted.chars().count() > MAX_LENGTH { content } else { quoted }
}

/// Cleans a message by removing URLs, mentions, and emojis, and truncating it to N characters.
pub fn clean(text: &str, max_chars: usize) -> Option<String> {
    if RE_COMMAND.is_match(text) {
        return None;
    }
    let text = RE_URL.replace_all(text, "");
    let text = RE_MENTION.replace_all(&text, |c: &regex::Captures| {
        if &c[1] == "#" {
            "#channel".to_string()
        } else {
            "@someone".to_string()
        }
    });
    let text = RE_EMOJI.replace_all(&text, ":$1:");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    Some(text.chars().take(max_chars).collect())
}

/// Converts a raw string into a valid channel name by lowercasing it and replacing invalid characters with hyphens.
pub fn channel_name(raw: &str) -> String {
    let s: String =
        raw.chars()
            .flat_map(|c| c.to_lowercase())
            .map(|c| {
                if c.is_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
    let s = s.trim_matches(|c| c == '-' || c == '_');
    if s.is_empty() { "chat".to_string() } else { s.to_string() }
}

#[allow(deprecated)]
/// Converts a channel ID into a valid channel name by looking it up in the cache and formatting it.
pub fn channel_name_for(
    ctx: &serenity::Context,
    channel_id: ChannelId,
) -> String {
    ctx.cache
        .channel(channel_id)
        .map(|c| channel_name(&c.name))
        .unwrap_or_else(|| "chat".to_string())
}

/// Fetches the recent message history from a channel before a given message ID.
pub async fn recent_history(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    before: MessageId,
    limit: u8,
) -> Vec<Message> {
    channel_id
        .messages(&ctx.http, GetMessages::new().before(before).limit(limit))
        .await
        .unwrap_or_default()
}

/// Fetch the recent channel history and end it with `target`.
pub async fn recent_history_until(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    target: &Message,
) -> Vec<Message> {
    let mut h = recent_history(ctx, channel_id, target.id, 30).await;
    h.reverse(); // API returns newest first
    h.push(target.clone());
    h
}
