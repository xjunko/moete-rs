use std::sync::Arc;

use tracing::{
    debug,
    error,
    warn,
};

use super::{
    Config,
    MoeteError,
    serenity,
};
use crate::regexes::{
    RE_EMOTE_CLEAN,
    RE_EMOTE_TYPED,
};

/// EmoteManager handles all emoji related operation.
#[derive(Default, Debug)]
pub struct EmoteManager {
    /// Came straight from the bot's application
    internal: Vec<serenity::Emoji>,
    /// Whitelisted servers
    external: Vec<serenity::Emoji>,
}

impl EmoteManager {
    pub fn new() -> Self { Self::default() }

    /// Adds an emoji to the manager.
    pub fn add_emoji(&mut self, emoji: serenity::Emoji) {
        if emoji.managed {
            self.external.push(emoji);
        } else {
            self.internal.push(emoji);
        }
    }

    /// Removes an emoji by its ID.
    pub fn remove_emoji_by_id(&mut self, id: u64) -> Option<serenity::Emoji> {
        if let Some(pos) = self.internal.iter().position(|e| e.id.get() == id) {
            Some(self.internal.remove(pos))
        } else if let Some(pos) =
            self.external.iter().position(|e| e.id.get() == id)
        {
            Some(self.external.remove(pos))
        } else {
            None
        }
    }

    /// Checks if the emoji is managed by ours.
    pub fn is_our_emoji(&self, id: u64) -> bool {
        self.internal.iter().any(|e| e.id.get() == id)
    }

    /// Fetches the bot emojis from Discord.
    async fn fetch_bot_emojis(
        ctx: &serenity::Context,
    ) -> Result<Vec<serenity::Emoji>, MoeteError> {
        let http: &serenity::Http = &ctx.http;
        let emojis: Vec<serenity::Emoji> =
            http.get_application_emojis().await?;
        Ok(emojis)
    }

    /// Fetches emojis from a guild by its ID.
    async fn fetch_guild_emojis_by_id(
        ctx: &serenity::Context,
        id: u64,
    ) -> Result<Vec<serenity::Emoji>, MoeteError> {
        let http: &serenity::Http = &ctx.http;
        let emojis: Vec<serenity::Emoji> =
            http.get_emojis(serenity::GuildId::new(id)).await?;
        Ok(emojis)
    }

    /// Fetches emojis from a guild by its name.
    async fn fetch_guild_emojis_by_name(
        ctx: &serenity::Context,
        query: &str,
    ) -> Result<Vec<serenity::Emoji>, MoeteError> {
        let http: &serenity::Http = &ctx.http;
        let cache: &serenity::Cache = &ctx.cache;
        let mut emojis: Vec<serenity::Emoji> = Vec::new();

        for guild_id in cache.guilds() {
            if let Some(name) = guild_id.name(cache) {
                if name.contains(query) {
                    emojis.extend(http.get_emojis(guild_id).await?);
                }
            } else {
                error!("Guild name not found in cache: {:?}", guild_id);
            }
        }
        Ok(emojis)
    }

    /// Fetches all the emojis that the bot can access.
    /// also tells if every server worked, a dead one shouldn't ruin the rest
    async fn fetch_guild_emojis(
        ctx: &serenity::Context,
        config: Arc<Config>,
    ) -> (Vec<serenity::Emoji>, bool) {
        let mut emojis: Vec<serenity::Emoji> = Vec::new();
        let mut complete = true;

        for query in
            config.moete.whitelisted.iter().chain(config.moete.owned.iter())
        {
            let found = if let Ok(id) = query.parse::<u64>() {
                Self::fetch_guild_emojis_by_id(ctx, id).await
            } else {
                Self::fetch_guild_emojis_by_name(ctx, query).await
            };

            match found {
                Ok(found) => {
                    debug!("Found {} emojis in guild {}", found.len(), query);
                    emojis.extend(found);
                },
                Err(err) => {
                    warn!("Failed to get emojis from guild {query}: {err}");
                    complete = false;
                },
            }
        }

        (emojis, complete)
    }

    /// Returns an iterator over all emojis the bot can access.
    pub fn global(&self) -> impl Iterator<Item = &serenity::Emoji> {
        // NOTE: tbh i would add a sort here but
        //       it needs allocation so...
        self.internal.iter().chain(self.external.iter())
    }

    /// The inner load function.
    async fn load_inner(
        &mut self,
        ctx: &serenity::Context,
        config: Arc<Config>,
    ) {
        match Self::fetch_bot_emojis(ctx).await {
            Ok(found) => self.internal = found,
            Err(err) => warn!("Failed to get the bot emojis: {err}"),
        }

        let (mut external, complete) =
            Self::fetch_guild_emojis(ctx, config).await;
        if !complete {
            // keep what we had, better than losing them until the next refresh
            for old in std::mem::take(&mut self.external) {
                if !external.iter().any(|e| e.id == old.id) {
                    external.push(old);
                }
            }
        }
        self.external = external;

        self.internal.sort_by(|a, b| a.name.cmp(&b.name));
        self.external.sort_by(|a, b| a.name.cmp(&b.name));

        debug!("Loaded {} bot emojis", self.internal.len());
        debug!("Loaded {} external emojis", self.external.len());
        debug!("Total {} emojis available", self.global().count());
    }

    /// Load the emojis we can use.
    pub async fn load(&mut self, ctx: &serenity::Context, config: Arc<Config>) {
        self.load_inner(ctx, config).await;
    }

    /// Refresh the emojis we can use.
    /// This will re-fetch all emojis from Discord.
    pub async fn refresh(
        &mut self,
        ctx: &serenity::Context,
        config: Arc<Config>,
    ) {
        self.load_inner(ctx, config).await;
    }

    /// Returns emoji if the word matches an emoji name.
    pub fn get(&self, name: &str) -> Option<&serenity::Emoji> {
        self.global()
            .filter(|e| e.available)
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// Returns emojis matching the names.
    pub fn get_many(&self, query: &str) -> Vec<&serenity::Emoji> {
        self.global()
            .filter(|e| e.available)
            .filter(|e| {
                e.name
                    .to_ascii_lowercase()
                    .contains(&query.to_ascii_lowercase())
            })
            .collect()
    }

    /// Returns emoji matching the ID.
    pub fn get_by_id(&self, id: u64) -> Option<&serenity::Emoji> {
        self.global().find(|e| e.id.get() == id)
    }

    /// turns typed emotes like :this: into real ones, nothing if there's none
    pub fn replace_typed(&self, text: &str) -> Option<String> {
        let mut found = false;
        let mut converted = String::new();

        // keeps the whitespace around so newlines survive
        for part in text.split_inclusive(char::is_whitespace) {
            let word = part.trim_end();

            if RE_EMOTE_TYPED.is_match(word)
                && let Some(emote) =
                    self.get(&RE_EMOTE_CLEAN.replace_all(word, ""))
            {
                converted.push_str(&emote.to_string());
                converted.push_str(&part[word.len()..]);
                found = true;
            } else {
                converted.push_str(part);
            }
        }

        found.then_some(converted)
    }

    /// Builds a text and transform it with emojis we can use.
    pub fn text(&self, text: &str) -> String {
        let content: Vec<String> = text
            .split(" ")
            .map(|word| {
                if let Some(e) = self.get(word) {
                    e.to_string()
                } else {
                    word.to_string()
                }
            })
            .collect();
        content.join(" ")
    }
}
