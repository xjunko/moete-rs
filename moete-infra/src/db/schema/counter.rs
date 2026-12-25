use sqlx::postgres;
use tracing::info;

pub async fn build(pool: &postgres::PgPool) -> Result<(), sqlx::Error> {
    let res_counters = sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS counters (
            user_id BIGSERIAL NOT NULL,
            word TEXT NOT NULL,
            count INT8 NOT NULL DEFAULT 0,
            CONSTRAINT unique_user UNIQUE (user_id, word)
        );
        "#,
    )
    .execute(pool)
    .await?;

    // indexes, a separate query because we _dont_ need them necessarily,
    // this is mostly for performance
    {
        let res_index = sqlx::query(
            r#"
        CREATE INDEX IF NOT EXISTS counters_word_count_idx
        ON counters (word, count DESC) INCLUDE (user_id);
        "#,
        )
        .execute(pool)
        .await?;

        if res_index.rows_affected() > 0 {
            info!(
                "Created index 'counters_word_count_idx' on counters(word, count DESC)."
            );
        }
    }

    match res_counters.rows_affected() {
        0 => info!("Table 'counters' already exists."),
        _ => info!("Created table 'counters'."),
    }

    Ok(())
}
