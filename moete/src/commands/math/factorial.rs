use moete_core::{
    MoeteContext,
    MoeteError,
};
use poise::CreateReply;

// anything bigger takes forever to loop through
const MAX_NUMBER: f64 = 1e12;

/// Calculate the factorial of a number.
#[poise::command(
    prefix_command,
    slash_command,
    category = "Math",
    aliases("factorials")
)]
pub async fn factorial(
    ctx: MoeteContext<'_>,
    #[description = "Number to calculate the factorial of"]
    #[rest]
    number: f64,
) -> Result<(), MoeteError> {
    if number > MAX_NUMBER {
        ctx.reply(format!("Number too big, the limit is {}.", MAX_NUMBER))
            .await?;
        return Ok(());
    }

    let embed = moete_discord::embed::create_embed()
        .title(format!("Factorials of {}", number))
        .description({
            let mut result: String = String::new();
            let limit = (number.sqrt() + 1.0) as u64;

            for i in 1..limit {
                if (number as u64).is_multiple_of(i) && result.len() < 1024 {
                    result.push_str(&format!(
                        "`{} x {} = {}` \n",
                        i,
                        (number as u64) / i,
                        number
                    ));
                }
            }
            result
        });

    ctx.send(CreateReply::default().embed(embed).reply(true)).await?;
    Ok(())
}
