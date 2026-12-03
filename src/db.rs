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

async fn seed_initial_data(pool: &SqlitePool) -> Result<(), Box<dyn std::error::Error>> {
    // 1. Seed initial admin account if members table is empty
    let (member_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM members")
        .fetch_one(pool)
        .await?;

    if member_count == 0 {
        let pw_hash = auth_service::hash_password("admin1234")?;
        sqlx::query(
            "INSERT INTO members (mb_id, mb_password, mb_name, mb_email, mb_level, mb_point)
             VALUES (?, ?, ?, ?, 10, 10000)",
        )
        .bind("admin")
        .bind(pw_hash)
        .bind("최고관리자")
        .bind("admin@localhost")
        .execute(pool)
        .await?;
        tracing::info!("초기 관리자 계정(admin / admin1234)을 생성했습니다.");
    }

    // 2. Seed initial board group and default boards
    let (board_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM boards")
        .fetch_one(pool)
        .await?;

    if board_count == 0 {
        sqlx::query(
            "INSERT OR IGNORE INTO board_groups (gr_id, gr_subject, order_num) VALUES ('community', '커뮤니티', 1)",
        )
        .execute(pool)
        .await?;

        sqlx::query(
            "INSERT INTO boards (bo_table, gr_id, bo_subject, bo_category_list, bo_skin, bo_list_level, bo_read_level, bo_write_level, bo_comment_level, bo_download_level, bo_read_point, bo_write_point, bo_comment_point, bo_download_point)
             VALUES
             ('notice', 'community', '공지사항', '공지,업데이트', 'basic', 1, 1, 10, 2, 1, 0, 0, 2, 0),
             ('free', 'community', '자유게시판', '잡담,질문,정보', 'basic', 1, 1, 2, 2, 2, 0, 10, 3, -5)",
        )
        .execute(pool)
        .await?;

        let (admin_id,): (i64,) = sqlx::query_as("SELECT id FROM members WHERE mb_id = 'admin'")
            .fetch_one(pool)
            .await?;

        sqlx::query(
            "INSERT INTO posts (bo_table, member_id, wr_name, wr_category, wr_subject, wr_content, is_notice)
             VALUES (?, ?, '최고관리자', '공지', '🎉 CRust 프레임워크 1차 빌드에 오신 것을 환영합니다!',
             '<p>안녕하세요! <strong>Rust(Axum) + SQLite FTS5 + MiniJinja + CRust_Editor</strong> 기반으로 구축된 차세대 그누보드형 프레임워크입니다.</p><p>관리자 계정(<code>admin / admin1234</code>)으로 로그인하여 <b>테마 전환, 회원 레벨 관리, 게시판 설정, 에디터 파일 첨부</b> 기능을 마음껏 테스트해 보세요! 💕</p>', 1)",
        )
        .bind("notice")
        .bind(admin_id)
        .execute(pool)
        .await?;

        tracing::info!("초기 게시판(notice, free) 및 환영 공지글을 생성했습니다.");
    }

    // 3. Seed initial custom pages (이용약관, 개인정보처리방침) if not present
    seed_default_custom_pages(pool).await?;

    Ok(())
}

async fn seed_default_custom_pages(pool: &SqlitePool) -> Result<(), Box<dyn std::error::Error>> {
    // 1. terms (이용약관)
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
                default_terms_html()
            }
        } else {
            default_terms_html()
        };

        sqlx::query(
            "INSERT INTO custom_pages (slug, title, content_html, is_published, created_at, updated_at)
             VALUES ('terms', '서비스 이용약관', ?, 1, datetime('now','localtime'), datetime('now','localtime'))",
        )
        .bind(terms_html)
        .execute(pool)
        .await?;
        tracing::info!("기본 이용약관 페이지(/page/terms)를 등록했습니다.");
    }

    // 2. privacy (개인정보처리방침)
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
                default_privacy_html()
            }
        } else {
            default_privacy_html()
        };

        sqlx::query(
            "INSERT INTO custom_pages (slug, title, content_html, is_published, created_at, updated_at)
             VALUES ('privacy', '개인정보처리방침', ?, 1, datetime('now','localtime'), datetime('now','localtime'))",
        )
        .bind(privacy_html)
        .execute(pool)
        .await?;
        tracing::info!("기본 개인정보처리방침 페이지(/page/privacy)를 등록했습니다.");
    }

    Ok(())
}

fn default_terms_html() -> String {
    r#"<h3>제1조 (목적)</h3>
<p>본 약관은 회사가 제공하는 커뮤니티 및 제반 서비스(이하 '서비스')의 이용과 관련하여 회사와 회원 간의 권리, 의무 및 책임사항을 규정함을 목적으로 합니다.</p>

<h3>제2조 (회원의 권리와 의무)</h3>
<ul>
    <li>회원은 관계법령, 본 약관의 규정, 이용안내 및 서비스와 관련하여 공지한 주의사항 등을 준수하여야 합니다.</li>
    <li>회원은 아이디와 비밀번호를 안전하게 관리할 책임이 있으며, 타인에게 양도하거나 대여할 수 없습니다.</li>
    <li>타인의 명예를 훼손하거나 불법적인 게시물을 작성하는 행위는 엄격히 금지됩니다.</li>
</ul>

<h3>제3조 (서비스의 제공 및 변경)</h3>
<p>회사는 안정적인 서비스 제공을 위해 최선을 다하며, 시스템 점검 또는 기술적 필요에 따라 서비스의 일부를 변경하거나 일시 중단할 수 있습니다.</p>"#.to_string()
}

fn default_privacy_html() -> String {
    r#"<h3>1. 개인정보의 수집 및 이용 목적</h3>
<p>회사는 회원가입, 원활한 고객상담, 각종 서비스의 제공을 위해 최초 회원가입 시 아래와 같은 개인정보를 수집하고 있습니다.</p>
<ul>
    <li><strong>수집 항목:</strong> 아이디, 비밀번호, 닉네임, 이메일 주소, 접속 IP, 서비스 이용 기록</li>
    <li><strong>이용 목적:</strong> 회원 식별, 부정 이용 방지, 알림 발송 및 커뮤니티 서비스 제공</li>
</ul>

<h3>2. 개인정보의 보유 및 이용 기간</h3>
<p>회원의 개인정보는 원칙적으로 회원 탈퇴 시 지체 없이 파기합니다. 단, 관계법령의 규정에 의하여 보존할 필요가 있는 경우 법령이 정한 기간 동안 안전하게 보관합니다.</p>

<h3>3. 이용자의 권리와 행사 방법</h3>
<p>회원은 언제든지 자신의 개인정보를 열람, 수정하거나 탈퇴(삭제)를 요청할 수 있습니다.</p>"#.to_string()
}
