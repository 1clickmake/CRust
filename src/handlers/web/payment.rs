use crate::error::AppError;
use crate::handlers::web::build_base_context;
use crate::middlewares::auth::{ensure_csrf_cookie, AuthContext};
use crate::services::payment_service::{self, PaymentConfig};
use crate::state::AppState;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect};
use axum::{Form, Json};
use axum_extra::extract::CookieJar;
use minijinja::context;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub struct AdminPaymentSaveForm {
    pub polar_enabled: Option<String>,
    pub polar_server: String,
    pub polar_access_token: String,
    pub polar_webhook_secret: String,
    pub coffee_product_id: String,
    pub coffee_usd: i64,
    pub paypal_enabled: Option<String>,
    pub paypal_mode: String,
    pub paypal_client_id: String,
    pub paypal_client_secret: String,
    pub paypal_webhook_id: String,
    pub csrf_token: Option<String>,
}

#[derive(Deserialize)]
pub struct PayPalReturnQuery {
    pub token: Option<String>,
}

#[derive(Deserialize)]
pub struct PolarCheckoutApiReq {
    pub product_key: Option<String>,
    pub email: Option<String>,
    pub amount_usd: Option<i64>,
}

async fn resolve_sponsor_amount_usd(
    pool: &sqlx::SqlitePool,
    cfg: &PaymentConfig,
    requested: Option<i64>,
) -> i64 {
    let fallback = cfg.coffee_usd.clamp(1, 10000);
    let Some(req_amt) = requested else {
        return fallback;
    };
    if let Ok(plugin) = crate::services::plugin_service::get_plugin(pool, "sponsor").await {
        if let Ok(map) = serde_json::from_str::<std::collections::HashMap<String, String>>(&plugin.config_json) {
            if let Some(raw_tiers) = map.get("sponsor_tiers_json") {
                if let Ok(tiers) = serde_json::from_str::<Vec<serde_json::Value>>(raw_tiers) {
                    if tiers.iter().any(|t| t["usd"].as_i64() == Some(req_amt)) {
                        return req_amt.clamp(1, 10000);
                    }
                }
            }
        }
    }
    fallback
}

fn infer_origin(headers: &HeaderMap, state: &AppState) -> String {
    crate::handlers::web::seo::resolve_base_url(headers, state)
}

pub async fn admin_payment_page(
    State(state): State<AppState>,
    auth: AuthContext,
    headers: HeaderMap,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    let _admin = auth.require_admin()?;
    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (_theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;
    let cfg = payment_service::load_config(&state.db).await;
    let orders = payment_service::list_recent_orders(&state.db).await;
    let origin = crate::handlers::web::seo::resolve_base_url(&headers, &state);

    let html = state.render_template(
        "admin/payment.html",
        context! {
            cfg => cfg,
            orders => orders,
            site_origin => origin,
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn admin_payment_save(
    State(state): State<AppState>,
    auth: AuthContext,
    Form(form): Form<AdminPaymentSaveForm>,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    auth.verify_csrf(form.csrf_token.as_deref())?;

    let cfg = PaymentConfig {
        polar_enabled: form.polar_enabled.is_some(),
        polar_server: if form.polar_server.trim().eq_ignore_ascii_case("production") {
            "production".to_string()
        } else {
            "sandbox".to_string()
        },
        polar_access_token: form.polar_access_token.trim().to_string(),
        polar_webhook_secret: form.polar_webhook_secret.trim().to_string(),
        coffee_product_id: form.coffee_product_id.trim().to_string(),
        coffee_usd: form.coffee_usd.clamp(1, 10000),
        paypal_enabled: form.paypal_enabled.is_some(),
        paypal_mode: if form.paypal_mode.trim().eq_ignore_ascii_case("live") {
            "live".to_string()
        } else {
            "sandbox".to_string()
        },
        paypal_client_id: form.paypal_client_id.trim().to_string(),
        paypal_client_secret: form.paypal_client_secret.trim().to_string(),
        paypal_webhook_id: form.paypal_webhook_id.trim().to_string(),
    };

    payment_service::save_config(&state.db, &cfg).await?;
    Ok(Redirect::to("/admin/payment?saved=1"))
}

pub async fn api_payment_config(State(state): State<AppState>) -> impl IntoResponse {
    let cfg = payment_service::load_config(&state.db).await;
    Json(json!({
        "success": true,
        "polar_enabled": cfg.polar_enabled && !cfg.polar_access_token.is_empty() && !cfg.coffee_product_id.is_empty(),
        "polar_server": cfg.polar_server,
        "paypal_enabled": cfg.paypal_enabled && !cfg.paypal_client_id.is_empty() && !cfg.paypal_client_secret.is_empty(),
        "paypal_mode": cfg.paypal_mode,
        "coffee_usd": cfg.coffee_usd,
    }))
}

pub async fn api_polar_checkout(
    State(state): State<AppState>,
    auth: AuthContext,
    headers: HeaderMap,
    Json(req): Json<PolarCheckoutApiReq>,
) -> impl IntoResponse {
    let cfg = payment_service::load_config(&state.db).await;
    let product_key = req.product_key.as_deref().unwrap_or("coffee").trim();
    let selected_usd = resolve_sponsor_amount_usd(&state.db, &cfg, req.amount_usd).await;
    let (product_id, amount_cents) = if product_key == "coffee" {
        (cfg.coffee_product_id.clone(), selected_usd * 100)
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Unsupported product key." })),
        );
    };

    let member_id = auth.member.as_ref().map(|m| m.id).unwrap_or(0);
    let mb_id = auth
        .member
        .as_ref()
        .map(|m| m.mb_id.clone())
        .unwrap_or_else(|| "guest".to_string());
    let buyer_email = req
        .email
        .as_deref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| auth.member.as_ref().map(|m| m.mb_email.clone()))
        .unwrap_or_default();

    let origin = match crate::handlers::web::seo::resolve_public_origin(&headers, &state) {
        Ok(o) => o,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": e.to_string() })),
            );
        }
    };
    let success_url = format!("{}/payment/complete?provider=polar&checkout_id={{CHECKOUT_ID}}", origin);

    let meta = json!({
        "product_key": product_key,
        "member_id": member_id,
        "mb_id": mb_id,
        "coffee_usd": cfg.coffee_usd
    });

    match payment_service::create_polar_checkout(
        &cfg,
        &product_id,
        amount_cents,
        &buyer_email,
        &success_url,
        &origin,
        meta,
    )
    .await
    {
        Ok((checkout_id, checkout_url)) => {
            let _ = payment_service::record_pending_order(
                &state.db,
                "polar",
                product_key,
                &checkout_id,
                member_id,
                &buyer_email,
                amount_cents,
                "usd",
            )
            .await;
            (
                StatusCode::OK,
                Json(json!({
                    "success": true,
                    "checkout_id": checkout_id,
                    "checkout_url": checkout_url,
                    "amount_usd": cfg.coffee_usd
                })),
            )
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": e.to_string() })),
        ),
    }
}

pub async fn api_polar_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let cfg = payment_service::load_config(&state.db).await;
    if cfg.polar_webhook_secret.is_empty() {
        return (StatusCode::SERVICE_UNAVAILABLE, "Webhook secret not configured");
    }

    let wid = headers.get("webhook-id").and_then(|v| v.to_str().ok()).unwrap_or("");
    let wts = headers.get("webhook-timestamp").and_then(|v| v.to_str().ok()).unwrap_or("");
    let wsig = headers.get("webhook-signature").and_then(|v| v.to_str().ok()).unwrap_or("");

    if !payment_service::verify_standard_webhook(&cfg.polar_webhook_secret, wid, wts, wsig, &body) {
        tracing::warn!("CRust Polar webhook signature verification failed (id={})", wid);
        return (StatusCode::UNAUTHORIZED, "Invalid webhook signature");
    }

    let Ok(payload) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "Invalid JSON");
    };

    let ev_type = payload["type"].as_str().unwrap_or("");
    if ev_type == "order.paid" || ev_type == "subscription.active" {
        let data = &payload["data"];
        let checkout_id = data["checkout_id"]
            .as_str()
            .or_else(|| data["id"].as_str())
            .unwrap_or("");
        let buyer_email = data["customer"]["email"]
            .as_str()
            .or_else(|| data["customer_email"].as_str())
            .unwrap_or("");
        let amount_cents = data["total_amount"].as_i64().unwrap_or(0);
        let product_key = data["metadata"]["product_key"].as_str().unwrap_or("coffee");
        let _ = payment_service::mark_order_paid(
            &state.db,
            checkout_id,
            buyer_email,
            amount_cents,
            product_key,
        )
        .await;
        let _ = crate::services::citem_service::mark_citem_order_paid(
            &state.db,
            checkout_id,
            buyer_email,
            amount_cents,
        )
        .await;
    }

    (StatusCode::OK, "OK")
}

pub async fn api_paypal_checkout(
    State(state): State<AppState>,
    auth: AuthContext,
    headers: HeaderMap,
    Json(req): Json<PolarCheckoutApiReq>,
) -> impl IntoResponse {
    let cfg = payment_service::load_config(&state.db).await;
    let product_key = req.product_key.as_deref().unwrap_or("coffee").trim();
    if product_key != "coffee" {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": "Unsupported product key." })),
        );
    }
    let selected_usd = resolve_sponsor_amount_usd(&state.db, &cfg, req.amount_usd).await;
    let amount_cents = selected_usd * 100;
    let member_id = auth.member.as_ref().map(|m| m.id).unwrap_or(0);
    let buyer_email = req
        .email
        .as_deref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| auth.member.as_ref().map(|m| m.mb_email.clone()))
        .unwrap_or_default();

    let origin = match crate::handlers::web::seo::resolve_public_origin(&headers, &state) {
        Ok(o) => o,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": e.to_string() })),
            );
        }
    };
    let return_url = format!("{}/api/payment/paypal/return", origin);
    let cancel_url = format!("{}/board/pro_apply", origin);

    match payment_service::create_paypal_order(
        &cfg,
        amount_cents,
        "USD",
        "CMAKE Coffee Support",
        &return_url,
        &cancel_url,
        product_key,
    )
    .await
    {
        Ok((order_id, approve_url)) => {
            let _ = payment_service::record_pending_order(
                &state.db,
                "paypal",
                product_key,
                &order_id,
                member_id,
                &buyer_email,
                amount_cents,
                "usd",
            )
            .await;
            (
                StatusCode::OK,
                Json(json!({
                    "success": true,
                    "order_id": order_id,
                    "approve_url": approve_url,
                    "amount_usd": cfg.coffee_usd
                })),
            )
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "success": false, "error": e.to_string() })),
        ),
    }
}

pub async fn api_paypal_return(
    State(state): State<AppState>,
    Query(q): Query<PayPalReturnQuery>,
) -> Redirect {
    let Some(order_id) = q.token.as_deref().map(|s| s.trim()).filter(|s| !s.is_empty()) else {
        return Redirect::to("/board/pro_apply");
    };
    let cfg = payment_service::load_config(&state.db).await;
    if let Ok(cap) = payment_service::capture_paypal_order(&cfg, order_id).await {
        let payer_email = cap["payer"]["email_address"].as_str().unwrap_or("");
        let _ = payment_service::mark_order_paid(
            &state.db,
            order_id,
            payer_email,
            cfg.coffee_usd.clamp(1, 10000) * 100,
            "coffee",
        )
        .await;
    }
    Redirect::to("/payment/complete?provider=paypal")
}

pub async fn api_paypal_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let cfg = payment_service::load_config(&state.db).await;
    let Ok(event) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "Invalid JSON");
    };
    if !payment_service::verify_paypal_webhook(&cfg, &headers, &event).await {
        return (StatusCode::UNAUTHORIZED, "Invalid PayPal webhook signature");
    }
    let ev_type = event["event_type"].as_str().unwrap_or("");
    if ev_type == "PAYMENT.CAPTURE.COMPLETED" {
        let order_id = event["resource"]["supplementary_data"]["related_ids"]["order_id"]
            .as_str()
            .or_else(|| event["resource"]["id"].as_str())
            .unwrap_or("");
        let product_key = event["resource"]["custom_id"].as_str().unwrap_or("coffee");
        if !order_id.is_empty() {
            let _ = payment_service::mark_order_paid(&state.db, order_id, "", 0, product_key).await;
        }
    }
    (StatusCode::OK, "OK")
}

pub async fn payment_complete_page() -> impl IntoResponse {
    Html(
        r#"<!DOCTYPE html>
<html lang="ko">
<head>
  <meta charset="UTF-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0" />
  <title>Payment Complete - CRust</title>
  <style>
    body { margin:0; min-height:100vh; display:grid; place-items:center; background:#020617; color:#f8fafc; font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif; padding:20px; }
    .card { max-width:420px; width:100%; background:#0f172a; border:1px solid rgba(56,189,248,0.35); border-radius:18px; padding:32px; text-align:center; }
    h2 { margin:10px 0 8px; color:#34d399; }
    p { color:#94a3b8; font-size:14px; line-height:1.6; margin:0 0 22px; }
    a { display:inline-block; padding:11px 22px; border-radius:10px; background:linear-gradient(135deg,#f59e0b,#ea580c); color:#fff; font-weight:700; text-decoration:none; }
  </style>
</head>
<body>
  <div class="card">
    <div style="font-size:44px;">☕💖</div>
    <h2>Thank you for your sponsorship!</h2>
    <p>Thank you so much for your generous support.<br>It means a lot to our ongoing development!</p>
    <a href="/">Back to Home</a>
  </div>
</body>
</html>"#,
    )
}
