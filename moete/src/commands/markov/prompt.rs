use moete_core::regexes::RE_MENTION;
use moete_discord::chat::{
    channel_name_for,
    clean,
    clean_text,
    quoted_id,
    strip_quote,
    tidy_name,
};
use serenity::all::{
    ChannelId,
    Message,
    MessageId,
    User,
};

use super::{
    persona_name,
    persona_of_message,
};
use crate::serenity;

// all of this has to match how the model was trained, don't tweak it casually
const SOMEONE: &str = "Someone";
const MAX_CHARS: usize = 300;
const MAX_LINES: usize = 4;
const MAX_TURNS: usize = 12;
const MAX_BYTES: usize = 3500;
const JOIN_SECONDS: i64 = 5 * 60;
const SILENCE_SECONDS: i64 = 30 * 60;

/// what the persona is answering
#[derive(Clone, Copy)]
pub enum Target<'a> {
    Message(&'a Message),
    /// made up message, so there's something to start from
    Starter {
        author: &'a User,
        text: &'a str,
        before: Option<MessageId>,
    },
    /// whatever was said last
    Latest {
        before: Option<MessageId>,
    },
}

impl<'a> Target<'a> {
    pub fn message(self) -> Option<&'a Message> {
        match self {
            Self::Message(message) => Some(message),
            _ => None,
        }
    }

    /// where the history ends
    pub fn before(self) -> Option<MessageId> {
        match self {
            Self::Message(message) => Some(message.id),
            Self::Starter { before, .. } | Self::Latest { before } => before,
        }
    }
}

struct Turn {
    name: String,
    /// who they replied to
    to: Option<String>,
    lines: Vec<String>,
    ids: Vec<u64>,
    end: i64,
}

impl Turn {
    fn new(name: String, text: String, message: &Message) -> Self {
        Self {
            name,
            to: None,
            lines: vec![text],
            ids: vec![message.id.get()],
            end: message.timestamp.unix_timestamp(),
        }
    }

    fn render(&self) -> String {
        let label = label(&self.name, self.to.as_deref());
        format!("{label}: {}", self.lines.join(" / "))
    }
}

/// `A > B` if A is replying to B. never to themselves or someone unknown
fn label(name: &str, to: Option<&str>) -> String {
    match to {
        Some(to) if to != name && to != SOMEONE => format!("{name} > {to}"),
        _ => name.to_string(),
    }
}

/// what to call people in the prompt. the one being imitated can't talk to
/// themselves, so they become someone else
fn user_name(id: u64, display: &str, target_persona_id: u64) -> String {
    if id == target_persona_id {
        return SOMEONE.to_string();
    }
    if let Some(name) = persona_name(id) {
        return name.to_string();
    }
    tidy_name(display)
        .filter(|name| super::persona_id(name).is_none())
        .unwrap_or_else(|| SOMEONE.to_string())
}

/// who really said it, nothing if it's just some bot
async fn speaker(message: &Message, target_persona_id: u64) -> Option<String> {
    if let Some(id) = persona_of_message(message.id).await {
        return persona_name(id).map(|name| name.to_string());
    }
    if let Some((id, name)) =
        moete_discord::webhook::repost_author(message.id).await
    {
        return Some(user_name(id, &name, target_persona_id));
    }
    if message.author.bot || message.webhook_id.is_some() {
        return None;
    }
    Some(user_name(
        message.author.id.get(),
        message.author.display_name(),
        target_persona_id,
    ))
}

/// who the message is replying to, our own replies only have the fake header
async fn replied_to(
    message: &Message,
    history: &[Message],
    target_persona_id: u64,
) -> Option<String> {
    let replied = message.referenced_message.as_deref().or_else(|| {
        let id = quoted_id(&message.content)?;
        history.iter().find(|m| m.id == id)
    })?;
    speaker(replied, target_persona_id).await
}

fn message_text(message: &Message) -> Option<String> {
    clean_text(strip_quote(&message.content), MAX_CHARS, |id| {
        if let Some(name) = persona_name(id) {
            return Some(name.to_string());
        }
        message
            .mentions
            .iter()
            .find(|user| user.id.get() == id && !user.bot)
            .and_then(|user| tidy_name(user.display_name()))
    })
}

/// commands and lone pings are just noise
fn is_noise(message: &Message) -> bool {
    let content = strip_quote(&message.content);
    clean(content, MAX_CHARS).is_none()
        || (RE_MENTION.is_match(content)
            && !RE_MENTION
                .replace_all(content, "")
                .chars()
                .any(char::is_alphanumeric))
}

fn push_message(
    turns: &mut Vec<Turn>,
    name: String,
    to: Option<String>,
    text: String,
    m: &Message,
) {
    let is_reply =
        m.message_reference.is_some() || quoted_id(&m.content).is_some();
    push_turn(turns, Turn { to, ..Turn::new(name, text, m) }, is_reply);
}

fn push_turn(turns: &mut Vec<Turn>, turn: Turn, is_reply: bool) {
    if let Some(last) = turns.last_mut() {
        let gap = turn.end - last.end;
        if gap > SILENCE_SECONDS {
            turns.clear(); // old conversation, not relevant anymore
        } else if last.name == turn.name
            && turn.name != SOMEONE
            && gap <= JOIN_SECONDS
            && !is_reply
        {
            if last.lines.len() >= MAX_LINES {
                last.lines.remove(0);
            }
            last.lines.extend(turn.lines);
            last.ids.extend(turn.ids);
            last.end = turn.end;
            return;
        }
    }

    turns.push(turn);
}

fn trim(turns: &mut Vec<Turn>) {
    // the last turn is the one being answered, so it always stays
    let size = |turns: &[Turn]| -> usize {
        turns.iter().map(|turn| turn.render().len() + 1).sum()
    };
    while turns.len() > 1
        && (turns.len() > MAX_TURNS || size(turns) > MAX_BYTES)
    {
        turns.remove(0);
    }
}

/// builds the prompt from the history (oldest first)
pub async fn build(
    ctx: &serenity::Context,
    channel_id: ChannelId,
    persona_id: u64,
    history: &[Message],
    target: Target<'_>,
) -> Option<String> {
    let persona = persona_name(persona_id)?;
    let mut turns: Vec<Turn> = Vec::new();

    for message in history {
        if !is_noise(message)
            && let Some(name) = speaker(message, persona_id).await
            && let Some(text) = message_text(message)
        {
            let to = replied_to(message, history, persona_id).await;
            push_message(&mut turns, name, to, text, message);
        }
    }

    match target {
        Target::Message(target) => {
            // no noise check, they're talking to us so it has to be in there
            let name = speaker(target, persona_id).await?;
            let text = message_text(target)?;
            let to = replied_to(target, history, persona_id).await;
            push_message(&mut turns, name, to, text, target);
            trim(&mut turns);

            // might be replying to something way older
            if let Some(replied) = target.referenced_message.as_deref()
                && !turns
                    .iter()
                    .any(|turn| turn.ids.contains(&replied.id.get()))
                && let Some(name) = speaker(replied, persona_id).await
                && let Some(text) = message_text(replied)
            {
                let before_last = turns.len() - 1;
                turns.insert(before_last, Turn::new(name, text, replied));
            }
        },
        Target::Starter { author, text, .. } => {
            let name =
                user_name(author.id.get(), author.display_name(), persona_id);
            let text = clean_text(text, MAX_CHARS, |id| {
                persona_name(id).map(|name| name.to_string())
            })?;
            let end = serenity::Timestamp::now().unix_timestamp();
            let turn =
                Turn { name, to: None, lines: vec![text], ids: vec![], end };
            push_turn(&mut turns, turn, false);
        },
        Target::Latest { .. } => {
            // the model never learned to answer itself
            while turns.last().is_some_and(|turn| turn.name == persona) {
                turns.pop();
            }
        },
    }
    trim(&mut turns);

    let last = turns.last()?;
    let answering = match target {
        Target::Latest { .. } => None, // just talking, not a reply
        _ => Some(last.name.as_str()),
    };

    // the model finishes the last line, so no space after the colon
    let channel = channel_name_for(ctx, channel_id);
    let chat = turns.iter().map(Turn::render).collect::<Vec<_>>().join("\n");
    Some(format!("#{channel}\n{chat}\n{}:", label(persona, answering)))
}
