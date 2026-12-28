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
use unicode_normalization::UnicodeNormalization;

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

/// which message the fake reply header points to
pub fn quoted_id(text: &str) -> Option<MessageId> {
    let header = text.lines().next().filter(|l| l.starts_with("-# ↪"))?;
    let (_, link) = header.split_once("](https://discord.com/channels/")?;
    let (link, _) = link.split_once(')')?;
    link.rsplit('/').next()?.parse().ok()
}

/// makes the fake reply header, `strip_quote` and `quoted_id` have to match this
async fn quote_header(message: &Message, guild_id: Option<GuildId>) -> String {
    let content = strip_quote(&message.content);
    let snippet: String = clean(content, 300)
        .unwrap_or_else(|| {
            RE_MENTION.replace_all(content, "@someone").into_owned()
        })
        .replace('\n', " ")
        .chars()
        .take(60)
        .collect();

    // the original is gone if we resent it, link to the new one
    let id = crate::webhook::repost_of(message.id).await.unwrap_or(message.id);

    // replied messages don't carry a guild id, so the caller has to give it
    format!(
        "-# ↪ [**{}**]({}): {}",
        message.author.name,
        id.link(message.channel_id, guild_id),
        snippet
    )
}

/// webhooks can't reply, so fake it with a header. skipped if it doesn't fit
pub async fn with_quote(
    content: String,
    replied: Option<&Message>,
    guild_id: Option<GuildId>,
) -> String {
    let Some(replied) = replied else { return content };

    let header = quote_header(replied, guild_id).await;
    let quoted = format!("{}\n{}", header, content);
    if quoted.chars().count() > MAX_LENGTH { content } else { quoted }
}

/// Cleans a message by removing URLs, mentions, and emojis, and truncating it to N characters.
pub fn clean(text: &str, max_chars: usize) -> Option<String> {
    if RE_COMMAND.is_match(text) {
        return None;
    }
    clean_text(text, max_chars, |_| None)
}

/// same as `clean` but keeps commands, and can turn mentions into names
pub fn clean_text(
    text: &str,
    max_chars: usize,
    name_of: impl Fn(u64) -> Option<String>,
) -> Option<String> {
    let text = RE_URL.replace_all(text, "");
    let text = RE_MENTION.replace_all(&text, |c: &regex::Captures| {
        if &c[1] == "#" {
            "#channel".to_string()
        } else {
            let name = c[2].parse().ok().and_then(&name_of);
            format!("@{}", name.as_deref().unwrap_or("someone"))
        }
    });
    let text = RE_EMOJI.replace_all(&text, ":$1:");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return None;
    }
    Some(text.chars().take(max_chars).collect())
}

/// turns a channel name into plain text, fancy fonts and emojis included
pub fn channel_name(raw: &str) -> String {
    let mut name = String::new();
    let mut in_gap = false;
    for c in raw.nfkc().flat_map(char::to_lowercase) {
        let is_valid = c.is_alphanumeric() || c == '-' || c == '_';
        if is_valid {
            name.push(c);
        } else if !in_gap {
            name.push('-');
        }
        in_gap = !is_valid;
    }

    let name = name.trim_matches(['-', '_']);
    if name.is_empty() { "chat".to_string() } else { name.to_string() }
}

/// makes a display name safe to use as `Name: text`
pub fn tidy_name(raw: &str) -> Option<String> {
    let name: String = raw
        .nfkc()
        .map(|c| if ":/@#`*|<>\\".contains(c) { ' ' } else { c })
        .collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name: String = name.chars().take(32).collect();
    let name = name.trim();

    if name.chars().any(char::is_alphanumeric) {
        Some(name.to_string())
    } else {
        None
    }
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

/// gets the last messages in a channel, oldest first
pub async fn recent_history(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    before: Option<MessageId>,
    limit: u8,
) -> Vec<Message> {
    let mut builder = GetMessages::new().limit(limit);
    if let Some(before) = before {
        builder = builder.before(before);
    }
    let mut history =
        channel_id.messages(&ctx.http, builder).await.unwrap_or_default();
    history.reverse(); // API returns newest first
    history
}
