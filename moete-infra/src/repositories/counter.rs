use sqlx::postgres;

use crate::counter::Counter;

pub async fn increment_or_upsert(
    pool: &postgres::PgPool,
    user_id: i64,
    word: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO counters (user_id, word, count)
        VALUES ($1, $2, 1)
        ON CONFLICT (user_id, word)
        DO UPDATE SET count = counters.count + 1",
    )
    .bind(user_id)
    .bind(word)
    .execute(pool)
    .await?;

    Ok(())
}

pub async fn find_by_word(
    pool: &postgres::PgPool,
    word: &str,
) -> Result<Vec<Counter>, sqlx::Error> {
    sqlx::query_as(
        "SELECT user_id, word, count
        FROM counters
        WHERE word = $1
        ORDER BY count DESC",
    )
    .bind(word)
    .fetch_all(pool)
    .await
}
