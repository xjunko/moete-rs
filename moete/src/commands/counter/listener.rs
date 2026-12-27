use std::collections::HashMap;
use std::env;

use moete_core::MoeteError;
use once_cell::sync::Lazy;
use tracing::warn;

use crate::serenity;

pub static WORDS: Lazy<HashMap<String, Vec<String>>> = Lazy::new(|| {
    let mut map = HashMap::new();
    let words_env = env::var("INSTANCE_WORD_LISTS").unwrap_or("".to_string());

    for entry in words_env.split("|").filter(|e| !e.trim().is_empty()) {
        let Some((main, variations)) = entry.split_once(":") else {
            warn!("Invalid word list entry, skipping: {}", entry);
            continue;
        };
        map.insert(
            main.to_string(),
            variations
                .split(",")
                .map(|s| s.to_string().to_ascii_lowercase())
                .collect(),
        );
    }
    map
});

pub static FLATTEN_WORDS: Lazy<Vec<String>> = Lazy::new(|| {
    let mut vec = Vec::new();

    for (main, variations) in &*WORDS {
        vec.push(main.to_lowercase());
        vec.extend(variations.clone());
    }

    vec
});

pub async fn on_message(
    _ctx: &serenity::Context,
    message: &serenity::Message,
    data: &moete_core::State,
) -> Result<(), MoeteError> {
    if message.author.bot {
        return Ok(());
    }

    if let Some(guild_id) = message.guild_id
        && let Some(database) = data.database.as_ref()
    {
        let configuration = moete_infra::services::configuration::get(
            database,
            guild_id.into(),
        )
        .await?;

        if !configuration.server.allow_word_counter.value {
            return Ok(());
        }
    }

    let content = message.content.to_lowercase();

    if FLATTEN_WORDS.iter().any(|w| content.contains(w)) {
        // ok great, now we just have to find the main word.
        let mut to_increment: Vec<String> = Vec::new();

        for (main, variations) in &*WORDS {
            for variation in variations {
                if content.contains(variation)
                    || content.contains(&main.to_lowercase())
                {
                    to_increment.push(main.clone());
                    break;
                }
            }
        }

        // increment in database
        if let Some(database) = data.database.as_ref() {
            for word in to_increment {
                moete_infra::services::counter::increment_word_for_user_id(
                    database,
                    message.author.id.into(),
                    &word,
                )
                .await?;
            }
        }
    }
    Ok(())
}
