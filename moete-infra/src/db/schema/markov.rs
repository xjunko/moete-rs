use sqlx::postgres;
use tracing::info;

pub async fn build(pool: &postgres::PgPool) -> Result<(), sqlx::Error> {
    // users
    let res_users = sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS users (
            id BIGSERIAL PRIMARY KEY NOT NULL,
            count INT8 NOT NULL DEFAULT 0
        );
        "#,
    )
    .execute(pool)
    .await?;

    // messages
    let res_messages = sqlx::query(
        r#"
        CREATE TABLE IF NOT EXISTS messages (
            id BIGSERIAL PRIMARY KEY NOT NULL,
            user_id INT8 REFERENCES users(id) NOT NULL,
            content TEXT NOT NULL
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
        CREATE INDEX IF NOT EXISTS messages_user_id_idx
        ON messages (user_id);
        "#,
        )
        .execute(pool)
        .await?;

        if res_index.rows_affected() > 0 {
            info!("Created index 'messages_user_id_idx' on messages(user_id).");
        }
    }

    match (res_users.rows_affected(), res_messages.rows_affected()) {
        (0, 0) => info!("Tables 'users' and 'messages' already exist."),
        (0, _) => {
            info!("Table 'users' already exists. Created table 'messages'.")
        },
        (_, 0) => {
            info!("Created table 'users'. Table 'messages' already exists.")
        },
        _ => info!("Created tables 'users' and 'messages'."),
    }

    Ok(())
}
