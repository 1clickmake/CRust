mod config;
mod db;
mod error;
mod events;
mod handlers;
mod i18n;
mod middlewares;
mod models;
mod services;
mod state;
mod storage;

use crate::config::AppConfig;
use crate::events::EventBus;
use crate::handlers::{api, web};
use crate::services::{file_service, theme_service};
use crate::state::AppState;
use crate::storage::build_storage_backend;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::middleware::{from_fn, from_fn_with_state, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use std::sync::Arc;
use tokio::sync::RwLock;
use tower_http::services::ServeDir;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = Arc::new(AppConfig::load("config.toml")?);

    tokio::fs::create_dir_all(format!("{}/editor", cfg.storage.upload_dir)).await?;
    tokio::fs::create_dir_all(format!("{}/board", cfg.storage.upload_dir)).await?;

    let pool = db::init_db(&cfg.database).await?;
    let active_theme_name = theme_service::load_active_theme(&pool).await;
    let setup_locked_flag = db::is_setup_locked(&pool).await;

    let storage = build_storage_backend(&cfg.storage);
    let events = Arc::new(EventBus::new(256));
    let i18n_data = Arc::new(i18n::load_translations());
    let jinja = Arc::new(AppState::build_jinja_env(i18n_data.clone()));

    let state = AppState {
        db: pool,
        config: cfg.clone(),
        active_theme: Arc::new(RwLock::new(active_theme_name.clone())),
        storage,
        events: events.clone(),
        jinja,
        i18n: i18n_data,
        setup_locked: Arc::new(std::sync::atomic::AtomicBool::new(setup_locked_flag)),
    };

    // Background EventBus listener (extensible hook dispatcher)
    events::listener::spawn_event_listener(state.clone());

    // Background Orphan Temp File Garbage Collector (runs every 6 hours)
    let gc_state = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(6 * 3600));
        loop {
            interval.tick().await;
            if let Ok(cleaned) = file_service::cleanup_orphan_temp_files(&gc_state).await {
                if cleaned > 0 {
                    tracing::info!("[OrphanGC] 미사용 임시 파일 {}건을 정리했습니다.", cleaned);
                }
            }
        }
    });

    let max_body = (cfg.storage.max_file_size_mb as usize) * 1024 * 1024 + 1024 * 1024;

    let app = Router::new()
        // Home & i18n & SEO
        .route("/", get(web::home::index))
        .route("/lang/{locale}", get(web::home::set_language))
        .route("/robots.txt", get(web::seo::robots_txt))
        .route("/sitemap.xml", get(web::seo::sitemap_xml))
        .route("/rss", get(web::seo::rss_feed))
        .route("/page/{slug}", get(web::ai_builder::custom_page_view))
        // Member
        .route("/member/login", get(web::member::login_page).post(web::member::login_submit))
        .route("/member/register", get(web::member::register_page).post(web::member::register_submit))
        .route("/member/logout", post(web::member::logout))
        .route("/member/profile", get(web::member::profile_page))
        .route("/member/profile/update", post(web::member::profile_update))
        .route("/member/profile/password", post(web::member::profile_password_update))
        .route("/member/memo", get(web::memo::memo_page))
        .route("/member/memo/send", post(web::memo::memo_send))
        .route("/member/memo/{id}/delete", post(web::memo::memo_delete))
        // Social OAuth2
        .route("/auth/oauth/{provider}", get(web::oauth::oauth_start))
        .route("/auth/oauth/{provider}/callback", get(web::oauth::oauth_callback))
        .route("/member/oauth/{provider}/unlink", post(web::oauth::oauth_unlink))
        // Board
        .route("/board/{bo_table}", get(web::board::list))
        .route("/board/{bo_table}/write", get(web::board::write_page).post(web::board::write_submit))
        .route("/board/{bo_table}/bulk-delete", post(web::board::bulk_delete_submit))
        .route("/board/{bo_table}/{post_id}", get(web::board::view))
        .route("/board/{bo_table}/{post_id}/edit", get(web::board::edit_page).post(web::board::edit_submit))
        .route("/board/{bo_table}/{post_id}/comment", post(web::board::comment_submit))
        .route("/board/{bo_table}/{post_id}/comment/{comment_id}/edit", post(web::board::comment_edit_submit))
        .route("/board/{bo_table}/{post_id}/comment/{comment_id}/delete", post(web::board::comment_delete_submit))
        .route("/board/{bo_table}/{post_id}/qna-accept/{comment_id}", post(web::board::qna_accept_submit))
        .route("/board/{bo_table}/{post_id}/delete", post(web::board::delete_submit))
        // Admin Dashboard
        .route("/admin", get(web::admin::dashboard))
        .route("/admin/visitors", get(web::admin::visitors_page))
        .route("/admin/settings", get(web::admin::settings_page).post(web::admin::settings_update))
        .route("/admin/pages", get(web::admin::pages_list))
        .route("/admin/pages/create", get(web::admin::page_create_page).post(web::admin::page_create_submit))
        .route("/admin/pages/edit/{slug}", get(web::admin::page_edit_page).post(web::admin::page_edit_submit))
        .route("/admin/pages/delete/{slug}", post(web::admin::page_delete_submit))
        .route("/admin/oauth", get(web::oauth::admin_oauth_page))
        .route("/admin/oauth/save", post(web::oauth::admin_oauth_save))
        .route("/admin/payment", get(web::payment::admin_payment_page))
        .route("/admin/payment/save", post(web::payment::admin_payment_save))
        .route("/admin/plugins", get(web::plugin::admin_plugins_page))
        .route("/admin/plugins/install", post(web::plugin::admin_plugins_install))
        .route("/admin/plugins/toggle", post(web::plugin::admin_plugins_toggle))
        .route("/admin/plugins/delete", post(web::plugin::admin_plugins_delete))
        .route("/admin/plugins/{id}/settings", get(web::plugin::admin_plugin_settings_page).post(web::plugin::admin_plugin_settings_save))
        .route("/api/plugins/{id}/widget.js", get(web::plugin::api_plugin_widget_js))
        .route("/citem", get(web::citem::citem_list_page))
        .route("/citem/{slug}", get(web::citem::citem_detail_page))
        .route("/citem/{slug}/order", post(web::citem::citem_order_submit))
        .route("/api/citem/{slug}/checkout", post(web::citem::api_citem_checkout))
        .route("/citem/download/{id}", get(web::citem::citem_download))
        .route("/mypage/citem", get(web::citem::citem_my_page))
        .route("/admin/citem", get(web::citem::admin_citem_page))
        .route("/admin/citem/save", post(web::citem::admin_citem_save))
        .route("/admin/citem/{id}/delete", post(web::citem::admin_citem_delete))
        .route("/api/payment/config", get(web::payment::api_payment_config))
        .route("/api/payment/polar/checkout", post(web::payment::api_polar_checkout))
        .route("/api/payment/polar/webhook", post(web::payment::api_polar_webhook))
        .route("/api/payment/paypal/checkout", post(web::payment::api_paypal_checkout))
        .route("/api/payment/paypal/return", get(web::payment::api_paypal_return))
        .route("/api/payment/paypal/webhook", post(web::payment::api_paypal_webhook))
        .route("/payment/complete", get(web::payment::payment_complete_page))
        .route("/admin/themes", get(web::admin::themes_page))
        .route("/admin/themes/activate", post(web::admin::themes_activate))
        .route("/admin/members", get(web::admin::members_page))
        .route("/admin/members/update", post(web::admin::members_update))
        .route("/admin/members/bulk-delete", post(web::admin::members_bulk_delete))
        .route("/admin/member-levels", get(web::admin::member_levels_page))
        .route("/admin/member-levels/update", post(web::admin::member_levels_update))
        .route("/admin/boards", get(web::admin::boards_page))
        .route("/admin/boards/create", post(web::admin::boards_create))
        .route("/admin/boards/update", post(web::admin::boards_update))
        .route("/admin/files", get(web::admin::files_page))
        .route("/admin/files/bulk-delete", post(web::admin::files_bulk_delete))
        .route("/admin/points", get(web::admin::points_page))
        .route("/admin/trash", get(web::admin::trash_page))
        .route("/admin/trash/post/restore", post(web::admin::trash_post_restore))
        .route("/admin/trash/post/purge", post(web::admin::trash_post_purge))
        .route("/admin/trash/post/bulk-restore", post(web::admin::trash_post_bulk_restore))
        .route("/admin/trash/post/bulk-purge", post(web::admin::trash_post_bulk_purge))
        .route("/admin/trash/comment/restore", post(web::admin::trash_comment_restore))
        .route("/admin/trash/comment/purge", post(web::admin::trash_comment_purge))
        .route("/admin/trash/comment/bulk-restore", post(web::admin::trash_comment_bulk_restore))
        .route("/admin/trash/comment/bulk-purge", post(web::admin::trash_comment_bulk_purge))
        .route("/admin/trash/empty", post(web::admin::trash_empty))
        .route("/admin/backup", get(web::admin::backup_page))
        .route("/admin/backup/download", get(web::admin::backup_download))
        .route("/admin/reports", get(web::admin::reports_page))
        .route("/admin/reports/update", post(web::admin::reports_update))
        .route("/admin/ai-settings", get(web::ai_builder::admin_ai_settings_page).post(web::ai_builder::admin_ai_settings_save))
        .route("/admin/ai-settings/models", post(web::ai_builder::admin_ai_settings_models))
        .route("/admin/ai-builder", get(web::ai_builder::admin_ai_builder_page))
        .route("/admin/ai-builder/plan", post(web::ai_builder::admin_ai_builder_plan))
        .route("/admin/ai-builder/apply", post(web::ai_builder::admin_ai_builder_apply))
        .route("/admin/ai-builder/rollback", post(web::ai_builder::admin_ai_builder_rollback))
        // API Endpoints (CEditor, Secure Download, Votes)
        .route("/api/editor/upload", post(api::editor_upload::upload_image))
        .route("/api/editor/file-upload", post(api::editor_upload::upload_file))
        .route("/api/download/{file_uuid}", get(api::download::download_file))
        .route("/api/board/{bo_table}/{post_id}/vote", post(api::board_api::vote_post))
        .route("/api/reports", post(api::report_api::submit_report))
        // Notifications API & SSE Stream
        .route("/api/notifications", get(api::notification_api::list_notifications))
        .route("/api/notifications/stream", get(api::notification_api::stream_notifications))
        .route("/api/notifications/read-all", post(api::notification_api::mark_all_read))
        .route("/api/notifications/{id}/read", post(api::notification_api::mark_read))
        // Theme Assets & Static Files
        .route("/theme-assets/{theme_name}/{*asset_path}", get(web::serve_theme_asset))
        .nest_service("/static", ServeDir::new("static"))
        .route("/uploads/{*key}", get(api::download::serve_upload_asset))
        .fallback(error::fallback_handler)
        .layer(DefaultBodyLimit::max(max_body))
        .layer(from_fn_with_state(state.clone(), setup_lock_middleware))
        .layer(from_fn_with_state(state.clone(), rate_limit_middleware))
        .layer(from_fn_with_state(state.clone(), security_headers_middleware))
        .layer(from_fn_with_state(state.clone(), visitor_logger_middleware))
        .layer(from_fn(error::error_page_middleware))
        .with_state(state);

    let addr = format!("{}:{}", cfg.server.host, cfg.server.port);
    if !cfg.server.dev_mode && cfg.security.public_base_url.trim().is_empty() {
        tracing::warn!("security.public_base_url is empty in production mode; configure it (e.g. https://forum.example.com) to lock OAuth and sitemap URLs.");
    }
    if setup_locked_flag {
        tracing::warn!("Initial setup lock is ACTIVE: public access is restricted to /member/login until admin changes the generated password from init_password.txt.");
    }
    tracing::info!("🚀 CRust 서버 시작: http://{} (활성 테마: {})", addr, active_theme_name);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await?;

    Ok(())
}

fn is_allowed_during_setup_lock(path: &str) -> bool {
    matches!(
        path,
        "/member/login"
            | "/member/logout"
            | "/member/profile"
            | "/member/profile/password"
            | "/favicon.ico"
    ) || path.starts_with("/static/")
        || path.starts_with("/theme-assets/")
        || path.starts_with("/lang/")
}

async fn setup_lock_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    if !state.setup_locked.load(std::sync::atomic::Ordering::Relaxed) {
        return next.run(req).await;
    }

    let path = req.uri().path();
    if is_allowed_during_setup_lock(path) {
        return next.run(req).await;
    }

    if path.starts_with("/api/") {
        return axum::response::IntoResponse::into_response((
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({
                "error": "Initial setup required. Administrator must change the generated password first."
            })),
        ));
    }

    if req.method() == axum::http::Method::GET
        && !matches!(path, "/robots.txt" | "/sitemap.xml" | "/rss")
        && !path.starts_with("/uploads/")
    {
        return axum::response::IntoResponse::into_response(axum::response::Redirect::to(
            "/member/login",
        ));
    }

    axum::response::IntoResponse::into_response((
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "Initial setup required. Administrator must sign in and change the default password first.",
    ))
}

static API_RATE_LIMIT: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Vec<i64>>>> =
    std::sync::OnceLock::new();

async fn rate_limit_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    let is_limited_route = req.method() == axum::http::Method::POST
        && (path == "/member/login"
            || path == "/member/register"
            || path == "/api/editor/upload"
            || path == "/api/editor/file-upload"
            || path == "/api/reports");
    if is_limited_route {
        let peer = req
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0);
        let ip = crate::middlewares::auth::extract_client_ip(
            peer,
            req.headers(),
            &state.config.security.trusted_proxies,
        );
        let now = chrono::Utc::now().timestamp();
        let lock = API_RATE_LIMIT.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
        let over_limit = {
            let mut map = lock.lock().unwrap();
            if map.len() > 2048 {
                map.retain(|_, v| v.iter().any(|&t| now - t < 60));
            }
            let hits = map.entry(ip).or_default();
            hits.retain(|&t| now - t < 60);
            if hits.len() >= 30 {
                true
            } else {
                hits.push(now);
                false
            }
        };
        if over_limit {
            return axum::response::IntoResponse::into_response((
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                "Too many requests. Please slow down.",
            ));
        }
    }
    next.run(req).await
}

async fn security_headers_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let is_https = crate::middlewares::auth::effective_cookie_secure(&state, req.headers());
    let mut resp = next.run(req).await;
    let h = resp.headers_mut();
    h.insert(
        axum::http::header::X_CONTENT_TYPE_OPTIONS,
        axum::http::HeaderValue::from_static("nosniff"),
    );
    h.insert(
        axum::http::header::X_FRAME_OPTIONS,
        axum::http::HeaderValue::from_static("SAMEORIGIN"),
    );
    h.insert(
        axum::http::header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    h.insert(
        axum::http::HeaderName::from_static("permissions-policy"),
        axum::http::HeaderValue::from_static("geolocation=(), microphone=(), camera=()"),
    );
    h.insert(
        axum::http::header::CONTENT_SECURITY_POLICY,
        axum::http::HeaderValue::from_static("frame-ancestors 'self'; base-uri 'self'; form-action 'self'"),
    );
    if is_https {
        h.insert(
            axum::http::header::STRICT_TRANSPORT_SECURITY,
            axum::http::HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    resp
}

async fn visitor_logger_middleware(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    if !path.starts_with("/static")
        && !path.starts_with("/theme-assets")
        && !path.starts_with("/uploads")
        && !path.ends_with(".ico")
        && !path.ends_with(".png")
        && !path.ends_with(".jpg")
        && !path.ends_with(".svg")
    {
        let peer = req
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0);
        let headers = req.headers();
        let ip = crate::middlewares::auth::extract_client_ip(
            peer,
            headers,
            &state.config.security.trusted_proxies,
        );

        let ua = headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let referrer = headers
            .get("referer")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();

        let db = state.db.clone();
        tokio::spawn(async move {
            let _ = sqlx::query(
                "INSERT INTO visitor_logs (ip, path, user_agent, referrer, created_at) VALUES (?, ?, ?, ?, CURRENT_TIMESTAMP)",
            )
            .bind(ip)
            .bind(path)
            .bind(ua)
            .bind(referrer)
            .execute(&db)
            .await;
        });
    }

    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::is_allowed_during_setup_lock;

    #[test]
    fn setup_lock_allowlist_permits_only_login_password_and_assets() {
        assert!(is_allowed_during_setup_lock("/member/login"));
        assert!(is_allowed_during_setup_lock("/member/logout"));
        assert!(is_allowed_during_setup_lock("/member/profile"));
        assert!(is_allowed_during_setup_lock("/member/profile/password"));
        assert!(is_allowed_during_setup_lock("/static/app.css"));
        assert!(is_allowed_during_setup_lock("/theme-assets/default/css/style.css"));
        assert!(is_allowed_during_setup_lock("/lang/ko"));

        assert!(!is_allowed_during_setup_lock("/"));
        assert!(!is_allowed_during_setup_lock("/member/register"));
        assert!(!is_allowed_during_setup_lock("/board/free"));
        assert!(!is_allowed_during_setup_lock("/admin"));
        assert!(!is_allowed_during_setup_lock("/api/notifications"));
        assert!(!is_allowed_during_setup_lock("/uploads/foo.png"));
        assert!(!is_allowed_during_setup_lock("/robots.txt"));
        assert!(!is_allowed_during_setup_lock("/member/profile/update"));
    }
}
