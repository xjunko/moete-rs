use sqlx::postgres;

use crate::repositories;

pub async fn increment_word_for_user_id(
    pool: &postgres::PgPool,
    user_id: i64,
    word: &str,
) -> Result<(), sqlx::Error> {
    repositories::counter::increment_or_upsert(pool, user_id, word).await
}

pub async fn get_counters(
    pool: &postgres::PgPool,
    word: &str,
) -> Result<Vec<crate::counter::Counter>, sqlx::Error> {
    repositories::counter::find_by_word(pool, word).await
}
