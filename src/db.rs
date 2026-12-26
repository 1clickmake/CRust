use crate::config::DatabaseConfig;
use crate::services::auth_service;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;

const SCHEMA_SQL: &str = include_str!("../plan/database_schema.sql");

pub async fn init_db(cfg: &DatabaseConfig) -> Result<SqlitePool, Box<dyn std::error::Error>> {
    let opts = SqliteConnectOptions::from_str(&cfg.url)?
        .create_if_missing(true)
        .foreign_keys(true);

    let pool = SqlitePoolOptions::new()
        .max_connections(cfg.max_connections)
        .connect_with(opts)
        .await?;

    // Execute full DDL & FTS5 triggers
    sqlx::raw_sql(SCHEMA_SQL).execute(&pool).await?;

    // Ensure payment plugin orders table exists
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS payment_orders (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            provider TEXT NOT NULL DEFAULT 'polar',
            product_key TEXT NOT NULL DEFAULT '',
            external_id TEXT NOT NULL DEFAULT '',
            member_id INTEGER NOT NULL DEFAULT 0,
            buyer_email TEXT NOT NULL DEFAULT '',
            amount_cents INTEGER NOT NULL DEFAULT 0,
            currency TEXT NOT NULL DEFAULT 'usd',
            status TEXT NOT NULL DEFAULT 'pending',
            created_at TEXT NOT NULL DEFAULT '',
            paid_at TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS installed_plugins (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            version TEXT NOT NULL,
            plugin_type TEXT NOT NULL DEFAULT 'light',
            enabled INTEGER NOT NULL DEFAULT 1,
            manifest_json TEXT NOT NULL DEFAULT '{}',
            config_json TEXT NOT NULL DEFAULT '{}',
            install_path TEXT NOT NULL DEFAULT '',
            port INTEGER NOT NULL DEFAULT 0,
            installed_at TEXT NOT NULL DEFAULT ''
        );",
    )
    .execute(&pool)
    .await?;

    seed_initial_data(&pool).await?;

    Ok(pool)
}

pub async fn is_setup_locked(pool: &SqlitePool) -> bool {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT cf_value FROM site_configs WHERE cf_key = 'must_change_admin_pw'")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
    matches!(row.as_ref().map(|(v,)| v.as_str()), Some("1"))
}

async fn seed_initial_data(pool: &SqlitePool) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Seed initial admin account if members table is empty
    let sys_lang = crate::i18n::get_site_default_lang(pool).await;
    crate::i18n::set_cached_default_lang(&sys_lang);
    let t = |k: &str| crate::i18n::tr_sys(&sys_lang, k, &[]);

    let (member_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM members")
        .fetch_one(pool)
        .await?;

    if member_count == 0 {
        let env_pw = std::env::var("CRUST_INITIAL_ADMIN_PASSWORD")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s.len() >= 8);
        let used_env_pw = env_pw.is_some();
        let init_pw = env_pw.unwrap_or_else(|| {
            use rand::{distributions::Alphanumeric, Rng};
            rand::thread_rng()
                .sample_iter(&Alphanumeric)
                .take(16)
                .map(char::from)
                .collect()
        });
        let pw_hash = auth_service::hash_password(&init_pw)?;
        sqlx::query(
            "INSERT INTO members (mb_id, mb_password, mb_name, mb_email, mb_level, mb_point)
             VALUES (?, ?, ?, ?, 10, 10000)",
        )
        .bind("admin")
        .bind(pw_hash)
        .bind(t("seed.admin_nick"))
        .bind("admin@localhost")
        .execute(pool)
        .await?;
        sqlx::query(
            "INSERT INTO site_configs (cf_key, cf_value) VALUES ('must_change_admin_pw', ?)
             ON CONFLICT(cf_key) DO UPDATE SET cf_value = excluded.cf_value",
        )
        .bind(if used_env_pw { "0" } else { "1" })
        .execute(pool)
        .await?;
        let pw_path = std::path::Path::new("init_password.txt");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(pw_path)
            {
                let _ = f.write_all(format!("admin:{}\n", init_pw).as_bytes());
            }
        }
        #[cfg(not(unix))]
        {
            let _ = std::fs::write(pw_path, format!("admin:{}\n", init_pw));
        }
        if used_env_pw {
            tracing::info!("Seeded initial administrator account (admin) using CRUST_INITIAL_ADMIN_PASSWORD.");
        } else {
            tracing::info!("Seeded initial administrator account (admin). Initial password written to init_password.txt (chmod 0600). Public access is locked until admin changes this password.");
        }
    }

    // 2. Seed initial board group and default boards
    let (board_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM boards")
        .fetch_one(pool)
        .await?;

    if board_count == 0 {
        sqlx::query(
            "INSERT OR IGNORE INTO board_groups (gr_id, gr_subject, order_num) VALUES ('community', ?, 1)",
        )
        .bind(t("seed.group_community"))
        .execute(pool)
        .await?;

        sqlx::query(
            "INSERT INTO boards (bo_table, gr_id, bo_subject, bo_category_list, bo_skin, bo_list_level, bo_read_level, bo_write_level, bo_comment_level, bo_download_level, bo_read_point, bo_write_point, bo_comment_point, bo_download_point)
             VALUES
             ('notice', 'community', ?, ?, 'basic', 1, 1, 10, 2, 1, 0, 0, 2, 0),
             ('free', 'community', ?, ?, 'basic', 1, 1, 2, 2, 2, 0, 10, 3, -5)",
        )
        .bind(t("seed.board_notice_title"))
        .bind(t("seed.board_notice_cats"))
        .bind(t("seed.board_free_title"))
        .bind(t("seed.board_free_cats"))
        .execute(pool)
        .await?;

        let (admin_id,): (i64,) = sqlx::query_as("SELECT id FROM members WHERE mb_id = 'admin'")
            .fetch_one(pool)
            .await?;

        sqlx::query(
            "INSERT INTO posts (bo_table, member_id, wr_name, wr_category, wr_subject, wr_content, is_notice)
             VALUES (?, ?, ?, ?, ?, ?, 1)",
        )
        .bind("notice")
        .bind(admin_id)
        .bind(t("seed.admin_nick"))
        .bind(t("seed.welcome_cat"))
        .bind(t("seed.welcome_title"))
        .bind(t("seed.welcome_body"))
        .execute(pool)
        .await?;

        tracing::info!("Seeded initial boards (notice, free) and welcome post.");
    }

    // 3. Seed initial custom pages (terms, privacy) if not present
    seed_default_custom_pages(pool, &sys_lang).await?;

    Ok(())
}

async fn seed_default_custom_pages(pool: &SqlitePool, sys_lang: &str) -> Result<(), Box<dyn std::error::Error>> {
    let t = |k: &str| crate::i18n::tr_sys(sys_lang, k, &[]);

    // 1. terms
    let terms_exists: Option<(String,)> = sqlx::query_as("SELECT slug FROM custom_pages WHERE slug = 'terms'")
        .fetch_optional(pool)
        .await?;
    if terms_exists.is_none() {
        let old_stip: Option<(String,)> = sqlx::query_as("SELECT cf_value FROM site_configs WHERE cf_key = 'stipulation'")
            .fetch_optional(pool)
            .await?;
        let terms_html = if let Some((stip,)) = old_stip {
            if !stip.trim().is_empty() {
                format!("<p style=\"white-space: pre-wrap; line-height: 1.7;\">{}</p>", ammonia::clean(&stip))
            } else {
                t("seed.terms_body")
            }
        } else {
            t("seed.terms_body")
        };

        sqlx::query(
            "INSERT INTO custom_pages (slug, title, content_html, is_published, created_at, updated_at)
             VALUES ('terms', ?, ?, 1, datetime('now','localtime'), datetime('now','localtime'))",
        )
        .bind(t("seed.terms_title"))
        .bind(terms_html)
        .execute(pool)
        .await?;
        tracing::info!("Seeded default Terms of Service page (/page/terms).");
    }

    // 2. privacy
    let privacy_exists: Option<(String,)> = sqlx::query_as("SELECT slug FROM custom_pages WHERE slug = 'privacy'")
        .fetch_optional(pool)
        .await?;
    if privacy_exists.is_none() {
        let old_priv: Option<(String,)> = sqlx::query_as("SELECT cf_value FROM site_configs WHERE cf_key = 'privacy'")
            .fetch_optional(pool)
            .await?;
        let privacy_html = if let Some((priv_text,)) = old_priv {
            if !priv_text.trim().is_empty() {
                format!("<p style=\"white-space: pre-wrap; line-height: 1.7;\">{}</p>", ammonia::clean(&priv_text))
            } else {
                t("seed.privacy_body")
            }
        } else {
            t("seed.privacy_body")
        };

        sqlx::query(
            "INSERT INTO custom_pages (slug, title, content_html, is_published, created_at, updated_at)
             VALUES ('privacy', ?, ?, 1, datetime('now','localtime'), datetime('now','localtime'))",
        )
        .bind(t("seed.privacy_title"))
        .bind(privacy_html)
        .execute(pool)
        .await?;
        tracing::info!("Seeded default Privacy Policy page (/page/privacy).");
    }

    Ok(())
}
