use std::collections::HashMap;
use std::time::Duration;

use moete_core::MoeteError;
use moete_discord::chat::{
    channel_name_for,
    clean,
    recent_history_until,
    strip_quote,
};
use once_cell::sync::Lazy;
use rand::seq::IndexedRandom;
use serenity::all::{
    ChannelId,
    CreateAllowedMentions,
    ExecuteWebhook,
    GetMessages,
    Message,
    MessageId,
    UserId,
};
use tokio::sync::Mutex;
use tracing::{
    info,
    warn,
};

use crate::commands::markov::{
    persona_id,
    persona_name,
};
use crate::serenity;

const RANDOM_PERSONA_CAMEOS: f32 = 0.01;

static LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

static MESSAGES: Lazy<Mutex<HashMap<u64, u64>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

/// Recent history for a command, ending on the last usable human message.
pub async fn context_before(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    before: Option<MessageId>,
) -> Option<Vec<Message>> {
    let mut builder = GetMessages::new().limit(30);
    if let Some(id) = before {
        builder = builder.before(id);
    }
    let mut h = channel_id.messages(&ctx.http, builder).await.ok()?;
    h.reverse();
    while h.last().is_some_and(|m| {
        m.author.bot
            || m.webhook_id.is_some()
            || clean(&m.content, 300).is_none()
    }) {
        h.pop();
    }
    if h.is_empty() { None } else { Some(h) }
}

// Pick other random persona, if possible else just fallback to the original persona.
async fn pick_diff_persona(
    ctx: &serenity::Context,
    guild_id: ::serenity::all::GuildId,
    reply_to_persona: u64,
    author_id: u64,
) -> u64 {
    let members = guild_id
        .members(ctx.http.clone(), None, None)
        .await
        .unwrap_or_default();
    let candidates: Vec<u64> = members
        .iter()
        .map(|m| m.user.id.get())
        .filter(|id| {
            *id != reply_to_persona
                && *id != author_id
                && persona_name(*id).is_some()
        })
        .collect();
    candidates.choose(&mut rand::rng()).copied().unwrap_or(reply_to_persona)
}

/// If the bot is mentioned, check if a persona name is mentioned too.
fn mentioned_persona(
    ctx: &serenity::Context,
    message: &serenity::Message,
) -> Option<u64> {
    let me = ctx.cache.current_user().id;
    if !message.mentions.iter().any(|u| u.id == me) {
        return None;
    }
    message
        .content
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .find_map(persona_id)
}

fn history_speaker(author_id: u64, target_persona_id: u64) -> &'static str {
    if author_id == target_persona_id {
        "Someone"
    } else {
        persona_name(author_id).unwrap_or("Someone")
    }
}

/// Build the two-message prompt and ask the model. Returns reply lines.
pub async fn ask(
    url: &str,
    api_key: &str,
    persona_id: u64,
    channel: &str,
    history: &[Message],
) -> Option<Vec<String>> {
    if url.is_empty() {
        return None;
    }
    let persona = persona_name(persona_id)?;

    // (speaker name, lines, last timestamp)
    let mut turns: Vec<(String, Vec<String>, i64)> = Vec::new();
    {
        let sent = MESSAGES.lock().await;
        for m in history {
            let (name, raw) = if let Some(uid) = sent.get(&m.id.get()) {
                (persona_name(*uid)?, strip_quote(&m.content))
            } else if m.author.bot || m.webhook_id.is_some() {
                // Other bots/webhooks, or our own unmapped old messages:
                // ignore so we never feed Discord noise to the model.
                continue;
            } else {
                (
                    history_speaker(m.author.id.get(), persona_id),
                    m.content.as_str(),
                )
            };
            let Some(text) = clean(raw, 300) else { continue };
            let ts = m.timestamp.unix_timestamp();
            let is_someone = name == "Someone";
            let join = turns.last().is_some_and(|(last_name, lines, end)| {
                last_name == name
                    && !is_someone
                    && lines.len() < 4
                    && ts.saturating_sub(*end) <= 300
                    && m.message_reference.is_none()
            });
            if join {
                let last = turns.last_mut().unwrap();
                last.1.push(text);
                last.2 = ts;
            } else {
                turns.push((name.to_string(), vec![text], ts));
            }
        }
    }
    if turns.is_empty() {
        return None;
    }

    // Max 2 Someone turns, but always keep the target (last) turn.
    let last_idx = turns.len() - 1;
    let mut someone = 0;
    let mut keep = vec![true; turns.len()];
    for i in (0..turns.len()).rev() {
        if turns[i].0 == "Someone" && i != last_idx {
            someone += 1;
            if someone > 2 {
                keep[i] = false;
            }
        }
    }
    let turns: Vec<_> = turns
        .into_iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(t, _)| t)
        .collect();

    // Last 6 turns, oldest first.
    let context = turns
        .iter()
        .rev()
        .take(6)
        .rev()
        .map(|(name, lines, _)| format!("{name}: {}", lines.join(" / ")))
        .collect::<Vec<_>>()
        .join("\n");

    info!("context: {}", context);

    let mut req = reqwest::Client::new()
        .post(format!("{}/v1/chat/completions", url.trim_end_matches('/')))
        .timeout(Duration::from_secs(60))
        .json(&serde_json::json!({
            "messages": [
                { "role": "system", "content": format!("You are {persona}, chatting with friends in #{channel}.") },
                { "role": "user", "content": context }
            ],
            "temperature": 0.9,
            "min_p": 0.05,
            "max_tokens": 80
        }));
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }

    let _guard = LOCK.lock().await;
    let res = match req.send().await {
        Ok(r) => match r.error_for_status() {
            Ok(r) => r,
            Err(e) => {
                warn!("LLM API error: {e}");
                return None;
            },
        },
        Err(e) => {
            warn!("LLM request failed: {e}");
            return None;
        },
    };
    let data: serde_json::Value = res.json().await.ok()?;
    let content = data["choices"][0]["message"]["content"].as_str()?;
    let lines: Vec<String> = content
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .take(6)
        .collect();
    if lines.is_empty() { None } else { Some(lines) }
}

#[cfg(test)]
mod tests {
    use super::history_speaker;
    use crate::commands::markov::PERSONAS;

    #[test]
    fn target_persona_author_is_labeled_someone() {
        let target_id = PERSONAS[0].0;

        assert_eq!(history_speaker(target_id, target_id), "Someone");
        assert_eq!(history_speaker(PERSONAS[1].0, target_id), PERSONAS[1].1);
        assert_eq!(history_speaker(0, target_id), "Someone");
    }
}

/// Post reply lines as the persona via the existing webhook.
pub async fn send_reply(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    persona_id: u64,
    reply_to: Option<&Message>,
    lines: Vec<String>,
) -> Result<(), MoeteError> {
    let Some(webhook) =
        moete_discord::webhook::get_or_create_webhook(ctx, channel_id).await
    else {
        return Ok(());
    };
    let Ok(user) = UserId::new(persona_id).to_user(&ctx.http).await else {
        return Ok(());
    };

    let header = reply_to.map(|m| {
        let snippet: String = clean(&m.content, 300)
            .unwrap_or_else(|| m.content.clone())
            .replace('\n', " ")
            .chars()
            .take(60)
            .collect();
        format!("-# ↪ [**{}**]({}): {}", m.author.name, m.link(), snippet)
    });

    for (i, line) in lines.iter().enumerate() {
        let content = if i == 0 && header.is_some() {
            format!("{}\n{line}", header.as_deref().unwrap_or(""))
        } else {
            line.clone()
        };
        if let Ok(Some(sent)) = webhook
            .execute(
                ctx,
                true,
                ExecuteWebhook::new()
                    .username(user.display_name())
                    .avatar_url(user.face())
                    .allowed_mentions(CreateAllowedMentions::new())
                    .content(content),
            )
            .await
        {
            MESSAGES.lock().await.insert(sent.id.get(), persona_id);
        }
        if i + 1 < lines.len() {
            tokio::time::sleep(Duration::from_millis(1200)).await;
        }
    }
    Ok(())
}

/// Called for every non-bot, non-webhook message.
pub async fn on_message(
    ctx: &serenity::Context,
    message: &serenity::Message,
    data: &moete_core::State,
) -> Result<(), MoeteError> {
    if message.author.bot || message.webhook_id.is_some() {
        return Ok(());
    }

    let Some(guild_id) = message.guild_id else { return Ok(()) };
    let Some(database) = data.database.as_ref() else { return Ok(()) };

    let config =
        moete_infra::services::configuration::get(database, guild_id.into())
            .await?;
    if !config.server.allow_markov_generation.value {
        return Ok(());
    }

    // are they replying to us?
    let replied_persona = if let Some(reply_id) =
        message.message_reference.as_ref().and_then(|r| r.message_id)
    {
        MESSAGES.lock().await.get(&reply_id.get()).copied()
    } else {
        None
    };

    // are they mentioning the bot + a persona name?
    let persona = if let Some(original) = replied_persona {
        // this was fairly annoying, so i tuned it down.
        if rand::random::<f32>() < RANDOM_PERSONA_CAMEOS {
            pick_diff_persona(ctx, guild_id, original, message.author.id.get())
                .await
        } else {
            original
        }
    } else if let Some(mentioned) = mentioned_persona(ctx, message) {
        mentioned
    } else {
        return Ok(());
    };

    let history = recent_history_until(ctx, message.channel_id, message).await;
    let channel = channel_name_for(ctx, message.channel_id);

    if let Some(lines) = ask(
        &data.config.services.llm_url,
        &data.config.services.llm_api_key,
        persona,
        &channel,
        &history,
    )
    .await
    {
        send_reply(ctx, message.channel_id, persona, Some(message), lines)
            .await?;
    }
    Ok(())
}
