use crate::error::AppError;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use chrono::Utc;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::Sha256;
use sqlx::{FromRow, SqlitePool};
use std::collections::HashMap;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PaymentConfig {
    pub polar_enabled: bool,
    pub polar_server: String,
    pub polar_access_token: String,
    pub polar_webhook_secret: String,
    pub coffee_product_id: String,
    pub coffee_usd: i64,
    pub paypal_enabled: bool,
    pub paypal_mode: String,
    pub paypal_client_id: String,
    pub paypal_client_secret: String,
    pub paypal_webhook_id: String,
}

impl Default for PaymentConfig {
    fn default() -> Self {
        Self {
            polar_enabled: false,
            polar_server: "sandbox".to_string(),
            polar_access_token: String::new(),
            polar_webhook_secret: String::new(),
            coffee_product_id: String::new(),
            coffee_usd: 1,
            paypal_enabled: false,
            paypal_mode: "sandbox".to_string(),
            paypal_client_id: String::new(),
            paypal_client_secret: String::new(),
            paypal_webhook_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct PaymentOrder {
    pub id: i64,
    pub provider: String,
    pub product_key: String,
    pub external_id: String,
    pub member_id: i64,
    pub buyer_email: String,
    pub amount_cents: i64,
    pub currency: String,
    pub status: String,
    pub created_at: String,
    pub paid_at: String,
}

pub async fn load_config(pool: &SqlitePool) -> PaymentConfig {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT cf_key, cf_value FROM site_configs WHERE cf_key LIKE 'payment_%'",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default();

    let map: HashMap<String, String> = rows.into_iter().collect();
    let mut cfg = PaymentConfig::default();

    if let Some(v) = map.get("payment_polar_enabled") {
        cfg.polar_enabled = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Some(v) = map.get("payment_polar_server") {
        if !v.trim().is_empty() {
            cfg.polar_server = v.trim().to_string();
        }
    }
    if let Some(v) = map.get("payment_polar_access_token") {
        cfg.polar_access_token = v.trim().to_string();
    }
    if let Some(v) = map.get("payment_polar_webhook_secret") {
        cfg.polar_webhook_secret = v.trim().to_string();
    }
    if let Some(v) = map.get("payment_coffee_product_id") {
        cfg.coffee_product_id = v.trim().to_string();
    }
    if let Some(v) = map.get("payment_coffee_usd") {
        if let Ok(n) = v.trim().parse::<i64>() {
            cfg.coffee_usd = n.clamp(1, 10000);
        }
    }
    if let Some(v) = map.get("payment_paypal_enabled") {
        cfg.paypal_enabled = v == "1" || v.eq_ignore_ascii_case("true");
    }
    if let Some(v) = map.get("payment_paypal_mode") {
        if !v.trim().is_empty() {
            cfg.paypal_mode = v.trim().to_string();
        }
    }
    if let Some(v) = map.get("payment_paypal_client_id") {
        cfg.paypal_client_id = v.trim().to_string();
    }
    if let Some(v) = map.get("payment_paypal_client_secret") {
        cfg.paypal_client_secret = v.trim().to_string();
    }
    if let Some(v) = map.get("payment_paypal_webhook_id") {
        cfg.paypal_webhook_id = v.trim().to_string();
    }
    cfg
}

async fn upsert_config(pool: &SqlitePool, key: &str, val: &str) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO site_configs (cf_key, cf_value) VALUES (?, ?)
         ON CONFLICT(cf_key) DO UPDATE SET cf_value = excluded.cf_value",
    )
    .bind(key)
    .bind(val)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn save_config(pool: &SqlitePool, cfg: &PaymentConfig) -> Result<(), AppError> {
    upsert_config(pool, "payment_polar_enabled", if cfg.polar_enabled { "1" } else { "0" }).await?;
    upsert_config(pool, "payment_polar_server", cfg.polar_server.trim()).await?;
    upsert_config(pool, "payment_polar_access_token", cfg.polar_access_token.trim()).await?;
    upsert_config(pool, "payment_polar_webhook_secret", cfg.polar_webhook_secret.trim()).await?;
    upsert_config(pool, "payment_coffee_product_id", cfg.coffee_product_id.trim()).await?;
    upsert_config(pool, "payment_coffee_usd", &cfg.coffee_usd.clamp(1, 10000).to_string()).await?;
    upsert_config(pool, "payment_paypal_enabled", if cfg.paypal_enabled { "1" } else { "0" }).await?;
    upsert_config(pool, "payment_paypal_mode", cfg.paypal_mode.trim()).await?;
    upsert_config(pool, "payment_paypal_client_id", cfg.paypal_client_id.trim()).await?;
    upsert_config(pool, "payment_paypal_client_secret", cfg.paypal_client_secret.trim()).await?;
    upsert_config(pool, "payment_paypal_webhook_id", cfg.paypal_webhook_id.trim()).await?;
    Ok(())
}

pub async fn record_pending_order(
    pool: &SqlitePool,
    provider: &str,
    product_key: &str,
    external_id: &str,
    member_id: i64,
    buyer_email: &str,
    amount_cents: i64,
    currency: &str,
) -> Result<(), AppError> {
    let now = Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    sqlx::query(
        "INSERT INTO payment_orders (provider, product_key, external_id, member_id, buyer_email, amount_cents, currency, status, created_at, paid_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 'pending', ?, '')",
    )
    .bind(provider)
    .bind(product_key)
    .bind(external_id)
    .bind(member_id)
    .bind(buyer_email)
    .bind(amount_cents)
    .bind(currency)
    .bind(now)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_order_paid(
    pool: &SqlitePool,
    external_id: &str,
    buyer_email: &str,
    amount_cents: i64,
    product_key: &str,
) -> Result<(), AppError> {
    let now = Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let res = sqlx::query(
        "UPDATE payment_orders SET status = 'paid', paid_at = ? WHERE external_id = ?",
    )
    .bind(&now)
    .bind(external_id)
    .execute(pool)
    .await?;

    if res.rows_affected() == 0 && !external_id.is_empty() {
        sqlx::query(
            "INSERT INTO payment_orders (provider, product_key, external_id, member_id, buyer_email, amount_cents, currency, status, created_at, paid_at)
             VALUES ('polar', ?, ?, 0, ?, ?, 'usd', 'paid', ?, ?)",
        )
        .bind(product_key)
        .bind(external_id)
        .bind(buyer_email)
        .bind(amount_cents)
        .bind(&now)
        .bind(&now)
        .execute(pool)
        .await?;
    }
    Ok(())
}

pub async fn list_recent_orders(pool: &SqlitePool) -> Vec<PaymentOrder> {
    sqlx::query_as::<_, PaymentOrder>(
        "SELECT id, provider, product_key, external_id, member_id, buyer_email, amount_cents, currency, status, created_at, paid_at
         FROM payment_orders ORDER BY id DESC LIMIT 50",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

pub async fn create_polar_checkout(
    cfg: &PaymentConfig,
    product_id: &str,
    amount_cents: i64,
    buyer_email: &str,
    success_url: &str,
    embed_origin: &str,
    metadata: serde_json::Value,
) -> Result<(String, String), AppError> {
    if !cfg.polar_enabled {
        return Err(AppError::BadRequest("Polar payment is currently disabled.".into()));
    }
    if cfg.polar_access_token.is_empty() || product_id.is_empty() {
        return Err(AppError::BadRequest("Polar token or product ID is not configured.".into()));
    }

    let api_url = if cfg.polar_server.eq_ignore_ascii_case("sandbox") {
        "https://sandbox-api.polar.sh/v1/checkouts/"
    } else {
        "https://api.polar.sh/v1/checkouts/"
    };

    let mut body = json!({
        "products": [product_id],
        "success_url": success_url,
        "metadata": metadata
    });
    if amount_cents > 0 {
        body["prices"] = json!({
            product_id: [{
                "amount_type": "fixed",
                "price_amount": amount_cents,
                "price_currency": "usd"
            }]
        });
    }
    if !embed_origin.trim().is_empty() {
        body["embed_origin"] = json!(embed_origin.trim());
    }
    let email_trimmed = buyer_email.trim();
    let is_valid_public_email = email_trimmed
        .split_once('@')
        .map(|(local, domain)| {
            let d = domain.to_lowercase();
            !local.is_empty()
                && d.contains('.')
                && !email_trimmed.contains(' ')
                && !matches!(d.as_str(), "test.com" | "example.com" | "example.org" | "example.net" | "localhost")
                && !d.ends_with(".test")
                && !d.ends_with(".local")
        })
        .unwrap_or(false);
    if is_valid_public_email {
        body["customer_email"] = json!(email_trimmed);
    }

    let client = reqwest::Client::new();
    let mut resp = client
        .post(api_url)
        .bearer_auth(&cfg.polar_access_token)
        .header("User-Agent", "CRust-Payment-Plugin/1.0")
        .json(&body)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("Polar communication error: {}", e)))?;

    let mut status = resp.status();
    let mut data: serde_json::Value = resp
        .json()
        .await
        .unwrap_or_else(|_| json!({}));

    if !status.is_success() && body.get("customer_email").is_some() {
        if let Some(obj) = body.as_object_mut() {
            obj.remove("customer_email");
        }
        resp = client
            .post(api_url)
            .bearer_auth(&cfg.polar_access_token)
            .header("User-Agent", "CRust-Payment-Plugin/1.0")
            .json(&body)
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .map_err(|e| AppError::Internal(format!("Polar communication error: {}", e)))?;
        status = resp.status();
        data = resp.json().await.unwrap_or_else(|_| json!({}));
    }

    if !status.is_success() {
        return Err(AppError::BadRequest(format!(
            "Failed to create Polar checkout: {}",
            data["detail"]
        )));
    }

    let checkout_id = data["id"].as_str().unwrap_or("").to_string();
    let checkout_url = data["url"].as_str().unwrap_or("").to_string();
    if checkout_url.is_empty() {
        return Err(AppError::Internal("Polar checkout_url is empty.".into()));
    }
    Ok((checkout_id, checkout_url))
}

pub fn verify_standard_webhook(
    secret: &str,
    webhook_id: &str,
    webhook_timestamp: &str,
    webhook_signature: &str,
    raw_body: &[u8],
) -> bool {
    if secret.is_empty() || webhook_id.is_empty() || webhook_timestamp.is_empty() || webhook_signature.is_empty() {
        return false;
    }
    let Ok(ts) = webhook_timestamp.parse::<i64>() else {
        return false;
    };
    if (Utc::now().timestamp() - ts).abs() > 300 {
        return false;
    }

    let key_bytes: Vec<u8> = if let Some(b64) = secret.strip_prefix("whsec_") {
        BASE64.decode(b64).unwrap_or_else(|_| secret.as_bytes().to_vec())
    } else {
        secret.as_bytes().to_vec()
    };

    let mut signed = Vec::with_capacity(webhook_id.len() + webhook_timestamp.len() + raw_body.len() + 2);
    signed.extend_from_slice(webhook_id.as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(webhook_timestamp.as_bytes());
    signed.push(b'.');
    signed.extend_from_slice(raw_body);

    for part in webhook_signature.split_whitespace() {
        if let Some(sig_b64) = part.strip_prefix("v1,") {
            if let Ok(sig_bytes) = BASE64.decode(sig_b64) {
                if let Ok(mut mac) = HmacSha256::new_from_slice(&key_bytes) {
                    mac.update(&signed);
                    if mac.verify_slice(&sig_bytes).is_ok() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn paypal_api_base(mode: &str) -> &'static str {
    if mode.eq_ignore_ascii_case("live") || mode.eq_ignore_ascii_case("production") {
        "https://api-m.paypal.com"
    } else {
        "https://api-m.sandbox.paypal.com"
    }
}

pub async fn get_paypal_access_token(cfg: &PaymentConfig) -> Result<String, AppError> {
    if !cfg.paypal_enabled {
        return Err(AppError::BadRequest("PayPal payment is currently disabled.".into()));
    }
    if cfg.paypal_client_id.is_empty() || cfg.paypal_client_secret.is_empty() {
        return Err(AppError::BadRequest("PayPal Client ID / Secret is not configured.".into()));
    }
    let url = format!("{}/v1/oauth2/token", paypal_api_base(&cfg.paypal_mode));
    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .basic_auth(&cfg.paypal_client_id, Some(&cfg.paypal_client_secret))
        .form(&[("grant_type", "client_credentials")])
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("PayPal authentication error: {}", e)))?;

    let status = resp.status();
    let data: serde_json::Value = resp.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        return Err(AppError::BadRequest(format!("PayPal OAuth failed: {}", data)));
    }
    data["access_token"]
        .as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| AppError::Internal("Missing PayPal access_token.".into()))
}

pub async fn create_paypal_order(
    cfg: &PaymentConfig,
    amount_cents: i64,
    currency: &str,
    description: &str,
    return_url: &str,
    cancel_url: &str,
    custom_id: &str,
) -> Result<(String, String), AppError> {
    let token = get_paypal_access_token(cfg).await?;
    let url = format!("{}/v2/checkout/orders", paypal_api_base(&cfg.paypal_mode));
    let value_str = if currency.eq_ignore_ascii_case("KRW") || currency.eq_ignore_ascii_case("JPY") {
        format!("{}", amount_cents)
    } else {
        format!("{:.2}", (amount_cents as f64) / 100.0)
    };
    let body = json!({
        "intent": "CAPTURE",
        "purchase_units": [{
            "custom_id": custom_id,
            "description": description,
            "amount": {
                "currency_code": currency.to_uppercase(),
                "value": value_str
            }
        }],
        "payment_source": {
            "paypal": {
                "experience_context": {
                    "return_url": return_url,
                    "cancel_url": cancel_url,
                    "user_action": "PAY_NOW"
                }
            }
        }
    });

    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .bearer_auth(&token)
        .json(&body)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("PayPal order creation error: {}", e)))?;

    let status = resp.status();
    let data: serde_json::Value = resp.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        return Err(AppError::BadRequest(format!("Failed to create PayPal order: {}", data)));
    }
    let order_id = data["id"].as_str().unwrap_or("").to_string();
    let approve_url = data["links"]
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|l| {
                    let rel = l["rel"].as_str().unwrap_or("");
                    rel == "payer-action" || rel == "approve"
                })
                .and_then(|l| l["href"].as_str())
        })
        .unwrap_or("")
        .to_string();

    if order_id.is_empty() || approve_url.is_empty() {
        return Err(AppError::Internal("PayPal approve_url is empty.".into()));
    }
    Ok((order_id, approve_url))
}

pub async fn capture_paypal_order(cfg: &PaymentConfig, order_id: &str) -> Result<serde_json::Value, AppError> {
    let token = get_paypal_access_token(cfg).await?;
    let url = format!("{}/v2/checkout/orders/{}/capture", paypal_api_base(&cfg.paypal_mode), order_id);
    let client = reqwest::Client::new();
    let resp = client
        .post(url)
        .bearer_auth(&token)
        .header("Content-Type", "application/json")
        .body("{}")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("PayPal capture error: {}", e)))?;

    let status = resp.status();
    let data: serde_json::Value = resp.json().await.unwrap_or_else(|_| json!({}));
    if !status.is_success() {
        return Err(AppError::BadRequest(format!("Failed to capture PayPal payment: {}", data)));
    }
    Ok(data)
}

pub async fn verify_paypal_webhook(
    cfg: &PaymentConfig,
    headers: &axum::http::HeaderMap,
    event_json: &serde_json::Value,
) -> bool {
    if cfg.paypal_webhook_id.is_empty() {
        return false;
    }
    let Ok(token) = get_paypal_access_token(cfg).await else {
        return false;
    };
    let h = |name: &str| -> String {
        headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string()
    };
    let verify_body = json!({
        "auth_algo": h("paypal-auth-algo"),
        "cert_url": h("paypal-cert-url"),
        "transmission_id": h("paypal-transmission-id"),
        "transmission_sig": h("paypal-transmission-sig"),
        "transmission_time": h("paypal-transmission-time"),
        "webhook_id": cfg.paypal_webhook_id,
        "webhook_event": event_json
    });
    let url = format!("{}/v1/notifications/verify-webhook-signature", paypal_api_base(&cfg.paypal_mode));
    let client = reqwest::Client::new();
    let Ok(resp) = client
        .post(url)
        .bearer_auth(&token)
        .json(&verify_body)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    else {
        return false;
    };
    let Ok(res_json) = resp.json::<serde_json::Value>().await else {
        return false;
    };
    res_json["verification_status"].as_str() == Some("SUCCESS")
}
