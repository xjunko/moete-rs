use moete_core::{
    MoeteContext,
    MoeteError,
};
use poise::CreateReply;
use serenity::all::Role;

use super::color::color_to_hex;
use crate::serenity;

// discord caps embeds at 25 fields, last one is for the total
const ROLES_PER_PAGE: usize = 24;

/// Lists all the custom color roles in this server.
#[poise::command(prefix_command, slash_command, category = "Role")]
pub async fn list(ctx: MoeteContext<'_>) -> Result<(), MoeteError> {
    let roles: Vec<Role> = {
        let Some(guild) = ctx.guild() else {
            ctx.say("This command can only be used in a server.").await?;
            return Ok(());
        };

        guild
            .roles
            .values()
            .filter(|r| r.name.starts_with("M#"))
            .cloned()
            .collect()
    };

    if roles.is_empty() {
        ctx.say("No custom color roles found in this server.").await?;
        return Ok(());
    }

    let data: &moete_core::State = ctx.data();
    let mut pages: Vec<serenity::CreateEmbed> = Vec::new();

    for chunk in roles.chunks(ROLES_PER_PAGE) {
        let mut embed = moete_discord::embed::create_embed()
            .title(format!("{} | Color Roles", data.config.discord.name))
            .description(
                "List of all self-assignable color roles in this server.",
            )
            .thumbnail(ctx.author().face());

        for role in chunk {
            embed = embed.field(
                role.name.clone(),
                format!("Hex: {}", color_to_hex(role.colour)),
                false,
            );
        }

        embed = embed.field(
            "Total Roles",
            format!("{} self-assignable color roles found.", roles.len()),
            false,
        );
        pages.push(embed);
    }

    if pages.len() > 1 {
        moete_discord::paginate::paginate_embed(ctx, pages).await?;
    } else if let Some(embed) = pages.pop() {
        ctx.send(CreateReply::default().embed(embed).reply(true)).await?;
    }

    Ok(())
}
