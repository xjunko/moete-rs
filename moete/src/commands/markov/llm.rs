use std::collections::HashSet;
use std::time::Duration;

use moete_core::MoeteError;
use moete_discord::chat::{
    recent_history,
    with_quote,
};
use once_cell::sync::Lazy;
use rand::seq::IndexedRandom;
use serenity::all::{
    ChannelId,
    CreateAllowedMentions,
    GuildId,
    UserId,
};
use tokio::sync::Mutex;
use tracing::{
    debug,
    warn,
};

use super::prompt::{
    self,
    Target,
};
use super::{
    persona_id,
    persona_name,
    persona_of_message,
    post_as,
};
use crate::serenity;

const RANDOM_PERSONA_CAMEOS: f32 = 0.001;
const HISTORY: u8 = 50;
const MAX_REPLY_LINES: usize = 6;
const MAX_TRIES: usize = 3;

static CLIENT: Lazy<reqwest::Client> = Lazy::new(reqwest::Client::new);

// the server only does one at a time anyway
static LOCK: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

static BUSY: Lazy<std::sync::Mutex<HashSet<ChannelId>>> =
    Lazy::new(|| std::sync::Mutex::new(HashSet::new()));

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// nothing to answer, or the channel is already waiting for one
    Skipped,
    Failed,
}

/// one reply per channel at a time, frees itself on drop
struct BusyChannel(ChannelId);

impl BusyChannel {
    fn claim(channel_id: ChannelId) -> Option<Self> {
        let is_free = BUSY.lock().unwrap().insert(channel_id);
        is_free.then(|| Self(channel_id))
    }
}

impl Drop for BusyChannel {
    fn drop(&mut self) { BUSY.lock().unwrap().remove(&self.0); }
}

/// asks the model, gives back the lines to send
async fn complete(
    url: &str,
    api_key: &str,
    prompt: &str,
) -> Option<Vec<String>> {
    let mut req = CLIENT
        .post(format!("{}/v1/completions", url.trim_end_matches('/')))
        .timeout(Duration::from_secs(60))
        .json(&serde_json::json!({
            "prompt": prompt,
            "stop": ["\n"], // one line is one turn
            "temperature": 0.7,
            "min_p": 0.05,
            "dry_multiplier": 0.8, // it likes to copy the chat otherwise
            "max_tokens": 160
        }));
    if !api_key.is_empty() {
        req = req.bearer_auth(api_key);
    }

    let res = req.send().await.and_then(|res| res.error_for_status());
    let data: serde_json::Value = match res {
        Ok(res) => res.json().await.ok()?,
        Err(err) => {
            warn!("LLM request failed: {err}");
            return None;
        },
    };

    let lines: Vec<String> = data["choices"][0]["text"]
        .as_str()?
        .split(" / ")
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .take(MAX_REPLY_LINES)
        .collect();
    if lines.is_empty() { None } else { Some(lines) }
}

/// lowercase words only, with spaces around so whole words can be matched
fn plain_words(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    format!(" {} ", words.join(" "))
}

/// drops lines that were already said in the chat, or twice in the reply
fn drop_repeats(prompt: &str, lines: &[String]) -> Vec<String> {
    let mut said: Vec<String> = prompt
        .lines()
        .filter_map(|line| line.split_once(": "))
        .flat_map(|(_, text)| text.split(" / "))
        .map(plain_words)
        .collect();

    let mut fresh = Vec::new();
    for line in lines {
        let words = plain_words(line);
        let count = words.split_whitespace().count();
        let is_repeat = said.iter().any(|old| match count {
            // people do say "lol" twice
            0 | 1 => false,
            2 => *old == words,
            _ => old.contains(&words),
        });
        if !is_repeat {
            fresh.push(line.clone());
            said.push(words);
        }
    }
    fresh
}

/// asks again if it only repeated what's already in the chat
async fn complete_fresh(
    url: &str,
    api_key: &str,
    prompt: &str,
) -> Option<Vec<String>> {
    let mut lines = complete(url, api_key, prompt).await?;
    for _ in 1..MAX_TRIES {
        let fresh = drop_repeats(prompt, &lines);
        if !fresh.is_empty() {
            return Some(fresh);
        }
        debug!("LLM repeated the chat, asking again: {lines:?}");
        match complete(url, api_key, prompt).await {
            Some(retry) => lines = retry,
            None => break,
        }
    }

    // still nothing new, a repeat is better than no answer
    let fresh = drop_repeats(prompt, &lines);
    if fresh.is_empty() { Some(lines) } else { Some(fresh) }
}

/// replies to the target as the persona
pub async fn respond(
    ctx: &serenity::Context,
    data: &moete_core::State,
    channel_id: ChannelId,
    persona_id: u64,
    target: Target<'_>,
) -> Outcome {
    let services = &data.config.services;
    if services.llm_url.is_empty() {
        return Outcome::Failed;
    }
    let Some(_busy) = BusyChannel::claim(channel_id) else {
        return Outcome::Skipped;
    };

    let lines = {
        let _guard = LOCK.lock().await;

        // has to be after the lock, else it's outdated by the time it's our turn
        let history =
            recent_history(ctx, channel_id, target.before(), HISTORY).await;
        let Some(prompt) =
            prompt::build(ctx, channel_id, persona_id, &history, target).await
        else {
            return Outcome::Skipped;
        };
        debug!("LLM prompt: {prompt}");

        complete_fresh(&services.llm_url, &services.llm_api_key, &prompt).await
    };
    let Some(lines) = lines else { return Outcome::Failed };

    // the model only knows emotes as :name:
    let lines: Vec<String> = {
        let emotes = data.emotes.lock().await;
        lines
            .into_iter()
            .map(|line| emotes.replace_typed(&line).unwrap_or(line))
            .collect()
    };

    for (i, line) in lines.into_iter().enumerate() {
        let content = if i == 0 {
            let replied = target.message();
            with_quote(line, replied, replied.and_then(|m| m.guild_id)).await
        } else {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            line
        };

        let mentions = CreateAllowedMentions::new();
        if !post_as(ctx, channel_id, persona_id, content, mentions).await {
            return if i == 0 { Outcome::Failed } else { Outcome::Sent };
        }
    }
    Outcome::Sent
}

/// picks some other persona, falls back to the original if there's none
async fn pick_diff_persona(
    ctx: &serenity::Context,
    guild_id: GuildId,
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

/// if the bot is mentioned, check if a persona name is in there too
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

/// answers replies to a persona, and mentions with a persona name in it
pub async fn on_message(
    ctx: &serenity::Context,
    message: &serenity::Message,
    data: &moete_core::State,
) -> Result<(), MoeteError> {
    let Some(guild_id) = message.guild_id else { return Ok(()) };
    let Some(database) = data.database.as_ref() else { return Ok(()) };

    let config =
        moete_infra::services::configuration::get(database, guild_id.into())
            .await?;
    if !config.server.allow_markov_generation.value {
        return Ok(());
    }

    // are they replying to us?
    let replied_persona =
        match message.message_reference.as_ref().and_then(|r| r.message_id) {
            Some(id) => persona_of_message(id).await,
            None => None,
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
        // same as the command, quietly ignore if they're not in the server
        if guild_id.member(ctx, UserId::new(mentioned)).await.is_err() {
            return Ok(());
        }
        mentioned
    } else {
        return Ok(());
    };

    // this can take a while, don't make the other listeners wait for it
    let (ctx, message, data) = (ctx.clone(), message.clone(), data.clone());
    let database = database.clone();
    tokio::spawn(async move {
        let channel_id = message.channel_id;
        let target = Target::Message(&message);
        let outcome = respond(&ctx, &data, channel_id, persona, target).await;

        if outcome == Outcome::Failed {
            super::text::post_generated(
                &ctx,
                &database,
                channel_id,
                persona,
                None,
                Some(&message),
            )
            .await;
        }
    });

    Ok(())
}
