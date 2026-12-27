use moete_core::MoeteContext;
use poise::serenity_prelude as serenity;
use serenity::all::CreateEmbedFooter;

use crate::color;

/// Creates a basic moete-branded embed.
pub fn create_embed() -> serenity::CreateEmbed {
    serenity::CreateEmbed::default()
        .color(color::get_random_color())
        .footer(CreateEmbedFooter::new(moete_core::version()))
}

/// server icon, or the author's avatar if there's none
pub fn guild_icon(ctx: MoeteContext<'_>) -> String {
    ctx.guild()
        .and_then(|guild| guild.icon_url())
        .unwrap_or_else(|| ctx.author().face())
}
