use moete_discord::recent::Recent;
use once_cell::sync::Lazy;
use serenity::all::{
    ChannelId,
    CreateAllowedMentions,
    MessageId,
    UserId,
};
use tokio::sync::Mutex;

use crate::serenity;

pub mod listener;

mod learn;
mod llm;
mod prompt;
mod random;
mod text;

pub fn commands()
-> Vec<poise::Command<moete_core::State, moete_core::MoeteError>> {
    vec![text::markov()]
}

const PERSONAS: &[(u64, &str)] = &[
    (224785877086240768, "Junko"),
    (255365914898333707, "Asperl"),
    (393201541630394368, "Nity"),
    (261815692150571009, "Neko"),
    (383468859211907083, "Mattsu"),
    (546976983012212746, "Arissa"),
    (658976239100362753, "aXccel"),
    (223367426526412800, "Bright"),
    (655023950689992706, "Nia"),
    (406463187052134411, "Mooth"),
    (315116686850129922, "Mystia"),
    (443022415451127808, "Salty"),
    (360256398933753856, "Zavents"),
    (286438559341215746, "Kagi"),
    (210065177574375424, "Eima"),
    (369858698941693953, "Amano"),
    (824537345541799976, "Piqi"),
    (304512418976104450, "WilsonYogi"),
    (922423503909687317, "Zed"),
    (736223131240497183, "rmhakurei"),
    (188610034849021952, "Reu"),
];

pub fn persona_name(id: u64) -> Option<&'static str> {
    PERSONAS.iter().find(|(uid, _)| *uid == id).map(|(_, n)| *n)
}

fn persona_id(word: &str) -> Option<u64> {
    PERSONAS
        .iter()
        .find(|(_, name)| name.eq_ignore_ascii_case(word))
        .map(|(uid, _)| *uid)
}

/// 1-based, same as what the users type
fn persona_index(id: u64) -> Option<i32> {
    PERSONAS.iter().position(|(uid, _)| *uid == id).map(|i| i as i32 + 1)
}

// message id -> persona that "said" it
static PERSONA_MESSAGES: Lazy<Mutex<Recent<u64>>> =
    Lazy::new(|| Mutex::new(Recent::default()));

async fn persona_of_message(id: MessageId) -> Option<u64> {
    PERSONA_MESSAGES.lock().await.get(id.get()).copied()
}

/// posts as the persona and remembers it, so people can reply to it
async fn post_as(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    persona_id: u64,
    content: String,
    mentions: CreateAllowedMentions,
) -> bool {
    let Ok(user) = UserId::new(persona_id).to_user(ctx).await else {
        return false;
    };
    let Some(sent) = moete_discord::webhook::send_as_user(
        ctx, channel_id, &user, content, mentions,
    )
    .await
    else {
        return false;
    };
    PERSONA_MESSAGES.lock().await.insert(sent.id.get(), persona_id);
    true
}

const COMMON_BOT_PREFIXES: &[&str] = &[
    ";", "t!", "pls ", "please ", "p ", "->", "!", "`", "``", ";;", "~>", ">",
    "<", "$", "k!", ".calc", ".ss", ".google", ".",
];
