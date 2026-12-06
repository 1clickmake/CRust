use crate::events::DomainEvent;
use crate::services::plugin_service::{self, BUILTIN_MESSENGER_ALERTS_ID};
use crate::state::AppState;
use std::collections::HashMap;
use std::time::Duration;

/// Central background EventBus listener.
/// Provides an extensible hook point for audit logging, webhooks, and future domain automation.
pub fn spawn_event_listener(state: AppState) {
    let mut rx = state.events.subscribe();
    tokio::spawn(async move {
        while let Ok(evt) = rx.recv().await {
            match &evt {
                DomainEvent::MemberJoined { member_id, mb_id } => {
                    tracing::info!("[EventBus] MemberJoined id={} mb_id={}", member_id, mb_id);
                }
                DomainEvent::PostCreated { post_id, bo_table, member_id } => {
                    tracing::info!(
                        "[EventBus] PostCreated board={} post_id={} member_id={:?}",
                        bo_table,
                        post_id,
                        member_id
                    );
                }
                DomainEvent::PostUpdated { post_id, bo_table } => {
                    tracing::info!("[EventBus] PostUpdated board={} post_id={}", bo_table, post_id);
                }
                DomainEvent::PostDeleted { post_id, bo_table } => {
                    tracing::info!("[EventBus] PostDeleted board={} post_id={}", bo_table, post_id);
                }
                DomainEvent::CommentCreated { comment_id, post_id, member_id } => {
                    tracing::info!(
                        "[EventBus] CommentCreated post_id={} comment_id={} member_id={:?}",
                        post_id,
                        comment_id,
                        member_id
                    );
                }
                DomainEvent::PointChanged { member_id, delta, balance_after, action } => {
                    tracing::info!(
                        "[EventBus] PointChanged member_id={} action={} delta={} balance={}",
                        member_id,
                        action,
                        delta,
                        balance_after
                    );
                }
                DomainEvent::ThemeChanged { old_theme, new_theme } => {
                    tracing::info!("[EventBus] ThemeChanged {} -> {}", old_theme, new_theme);
                }
                DomainEvent::NotificationCreated {
                    member_id,
                    noti_id,
                    noti_type,
                    message,
                    target_url,
                } => {
                    tracing::debug!(
                        "[EventBus] NotificationCreated id={} member_id={} type={} url={:?} msg={}",
                        noti_id,
                        member_id,
                        noti_type,
                        target_url,
                        message
                    );
                }
            }

            if matches!(
                evt,
                DomainEvent::MemberJoined { .. }
                    | DomainEvent::PostCreated { .. }
                    | DomainEvent::CommentCreated { .. }
            ) {
                let st = state.clone();
                tokio::spawn(async move {
                    dispatch_messenger_alerts(&st, evt).await;
                });
            }
        }
    });
}

fn is_flag_enabled(cfg: &HashMap<String, String>, key: &str, default_val: bool) -> bool {
    match cfg.get(key).map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("1") | Some("true") | Some("yes") | Some("on") => true,
        Some("0") | Some("false") | Some("no") | Some("off") => false,
        _ => default_val,
    }
}

fn format_member_joined_message(member_id: i64, mb_id: &str, base_url: &str) -> String {
    let base = base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        format!("👤 [CRust] 신규 회원가입\n• 아이디: {} (ID #{})", mb_id, member_id)
    } else {
        format!(
            "👤 [CRust] 신규 회원가입\n• 아이디: {} (ID #{})\n• 관리자: {}/admin/members",
            mb_id, member_id, base
        )
    }
}

fn format_post_created_message(
    bo_table: &str,
    post_id: i64,
    subject: &str,
    author: &str,
    base_url: &str,
) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let title = if subject.trim().is_empty() { "(제목 없음)" } else { subject.trim() };
    let writer = if author.trim().is_empty() { "Guest" } else { author.trim() };
    if base.is_empty() {
        format!(
            "📝 [CRust] 새 게시글 등록\n• 게시판: {}\n• 제목: {}\n• 작성자: {}",
            bo_table, title, writer
        )
    } else {
        format!(
            "📝 [CRust] 새 게시글 등록\n• 게시판: {}\n• 제목: {}\n• 작성자: {}\n• 링크: {}/board/{}/{}",
            bo_table, title, writer, base, bo_table, post_id
        )
    }
}

fn format_comment_created_message(
    bo_table: &str,
    post_id: i64,
    comment_id: i64,
    subject: &str,
    base_url: &str,
) -> String {
    let base = base_url.trim().trim_end_matches('/');
    let title = if subject.trim().is_empty() { "(게시글)" } else { subject.trim() };
    if base.is_empty() {
        format!(
            "💬 [CRust] 새 댓글 등록\n• 게시글: {} (#{}, 댓글 #{})",
            title, post_id, comment_id
        )
    } else {
        format!(
            "💬 [CRust] 새 댓글 등록\n• 게시글: {}\n• 링크: {}/board/{}/{}#comment-{}",
            title, base, bo_table, post_id, comment_id
        )
    }
}

async fn dispatch_messenger_alerts(state: &AppState, evt: DomainEvent) {
    let Ok(plugin) = plugin_service::get_plugin(&state.db, BUILTIN_MESSENGER_ALERTS_ID).await else {
        return;
    };
    if plugin.enabled != 1 {
        return;
    }

    let cfg: HashMap<String, String> =
        serde_json::from_str(&plugin.config_json).unwrap_or_default();
    let base_url = cfg.get("site_base_url").map(|s| s.as_str()).unwrap_or("");

    let message = match evt {
        DomainEvent::MemberJoined { member_id, mb_id } => {
            if !is_flag_enabled(&cfg, "notify_member_joined", true) {
                return;
            }
            format_member_joined_message(member_id, &mb_id, base_url)
        }
        DomainEvent::PostCreated { post_id, bo_table, .. } => {
            if !is_flag_enabled(&cfg, "notify_post_created", true) {
                return;
            }
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT wr_subject, wr_name FROM posts WHERE id = ?",
            )
            .bind(post_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
            let (subject, author) = row.unwrap_or_default();
            format_post_created_message(&bo_table, post_id, &subject, &author, base_url)
        }
        DomainEvent::CommentCreated { comment_id, post_id, .. } => {
            if !is_flag_enabled(&cfg, "notify_comment_created", false) {
                return;
            }
            let row: Option<(String, String)> = sqlx::query_as(
                "SELECT bo_table, wr_subject FROM posts WHERE id = ?",
            )
            .bind(post_id)
            .fetch_optional(&state.db)
            .await
            .unwrap_or(None);
            let (bo_table, subject) = row.unwrap_or_else(|| ("free".to_string(), String::new()));
            format_comment_created_message(&bo_table, post_id, comment_id, &subject, base_url)
        }
        _ => return,
    };

    let tg_token = cfg.get("telegram_bot_token").map(|s| s.trim()).unwrap_or("");
    let tg_chat = cfg.get("telegram_chat_id").map(|s| s.trim()).unwrap_or("");
    let slack_url = cfg.get("slack_webhook_url").map(|s| s.trim()).unwrap_or("");
    let discord_url = cfg.get("discord_webhook_url").map(|s| s.trim()).unwrap_or("");

    if (tg_token.is_empty() || tg_chat.is_empty()) && slack_url.is_empty() && discord_url.is_empty() {
        return;
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    if !tg_token.is_empty() && !tg_chat.is_empty() {
        let tg_url = format!("https://api.telegram.org/bot{}/sendMessage", tg_token);
        let body = serde_json::json!({
            "chat_id": tg_chat,
            "text": &message,
            "disable_web_page_preview": true,
        });
        if let Err(e) = client.post(&tg_url).json(&body).send().await {
            tracing::warn!("[messenger_alerts] Telegram send error: {}", e);
        }
    }

    if !slack_url.is_empty() {
        let body = serde_json::json!({ "text": &message });
        if let Err(e) = client.post(slack_url).json(&body).send().await {
            tracing::warn!("[messenger_alerts] Slack send error: {}", e);
        }
    }

    if !discord_url.is_empty() {
        let body = serde_json::json!({ "content": &message });
        if let Err(e) = client.post(discord_url).json(&body).send().await {
            tracing::warn!("[messenger_alerts] Discord send error: {}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flag_defaults_and_overrides() {
        let mut cfg = HashMap::new();
        assert!(is_flag_enabled(&cfg, "notify_member_joined", true));
        assert!(!is_flag_enabled(&cfg, "notify_comment_created", false));

        cfg.insert("notify_member_joined".into(), "0".into());
        cfg.insert("notify_comment_created".into(), "1".into());
        assert!(!is_flag_enabled(&cfg, "notify_member_joined", true));
        assert!(is_flag_enabled(&cfg, "notify_comment_created", false));
    }

    #[test]
    fn test_message_formatting() {
        let m1 = format_member_joined_message(42, "hades", "https://forum.cmake.work/");
        assert!(m1.contains("hades"));
        assert!(m1.contains("https://forum.cmake.work/admin/members"));

        let m2 = format_post_created_message("free", 7, "Hello CRust", "admin", "https://forum.cmake.work");
        assert!(m2.contains("Hello CRust"));
        assert!(m2.contains("https://forum.cmake.work/board/free/7"));

        let m3 = format_comment_created_message("free", 7, 99, "Hello CRust", "");
        assert!(m3.contains("댓글 #99"));
    }
}
