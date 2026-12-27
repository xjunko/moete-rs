use once_cell::sync::Lazy;
use regex::Regex;

// generic
pub static RE_URL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\[[^\]]*\]\(\s*<?https?://[^)]*\)|<?https?://\S+").unwrap()
});

// emotes
pub static RE_EMOTE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<.*?:\w*:\d*>").unwrap());
pub static RE_EMOTE_TYPED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(\B(:|;|\.)[a-zA-Z0-9_-]+(:|;|\.)\B)").unwrap());
pub static RE_EMOTE_CLEAN: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(:|;|\.)").unwrap());

// discord
pub static RE_MENTION: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<(@[!&]?|#)(\d+)>").unwrap());

pub static RE_EMOJI: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<a?:(\w+):\d+>").unwrap()); // TODO: do we really need to duplicate this?

// : and # are also used in normal messages, so only catch markov there
pub static RE_COMMAND: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:[!?.$;/~%&+=-]{1,2}[a-z]|(?:t!|k!|e!|e#|pls |p )\S|[:#](?:markov|deep)\b)").unwrap()
});
