use crate::error::AppError;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CItemProduct {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub target_app: String,
    pub price_cents: i64,
    pub polar_product_id: String,
    pub demo_url: String,
    pub thumbnail_url: String,
    pub file_path: String,
    pub file_name: String,
    pub description_html: String,
    pub download_count: i64,
    #[sqlx(default)]
    pub view_count: i64,
    pub download_days: i64,
    pub is_active: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CItemPurchasedItem {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub target_app: String,
    pub price_cents: i64,
    pub file_name: String,
    pub order_id: i64,
    pub order_dl_count: i64,
    pub expires_at: String,
    pub is_expired: i64,
    pub purchased_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CItemOrderAccess {
    pub id: i64,
    pub order_dl_count: i64,
    pub expires_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CItemOrderView {
    pub id: i64,
    pub member_id: i64,
    pub item_id: i64,
    pub item_title: String,
    pub item_slug: String,
    pub buyer_name: String,
    pub buyer_email: String,
    pub amount_cents: i64,
    pub payment_provider: String,
    pub provider_order_id: String,
    pub status: String,
    pub expires_at: String,
    pub order_dl_count: i64,
    pub created_at: String,
}

pub async fn ensure_citem_schema(pool: &SqlitePool) {
    let _ = sqlx::query("ALTER TABLE plugin_citem_items ADD COLUMN download_days INTEGER NOT NULL DEFAULT 30")
        .execute(pool)
        .await;
    let _ = sqlx::query("ALTER TABLE plugin_citem_items ADD COLUMN view_count INTEGER NOT NULL DEFAULT 0")
        .execute(pool)
        .await;
    let _ = sqlx::query("ALTER TABLE plugin_citem_orders ADD COLUMN expires_at TEXT NOT NULL DEFAULT ''")
        .execute(pool)
        .await;
    let _ = sqlx::query("ALTER TABLE plugin_citem_orders ADD COLUMN order_dl_count INTEGER NOT NULL DEFAULT 0")
        .execute(pool)
        .await;
}

pub async fn is_citem_enabled(pool: &SqlitePool) -> bool {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT enabled FROM installed_plugins WHERE id = 'citem' LIMIT 1",
    )
    .fetch_optional(pool)
    .await
    .unwrap_or(None);
    matches!(row, Some((1,)))
}

pub async fn list_active_items(
    pool: &SqlitePool,
    target_filter: Option<&str>,
    sort_by: &str,
) -> Result<Vec<CItemProduct>, AppError> {
    ensure_citem_schema(pool).await;
    let target = target_filter.unwrap_or("").trim();
    let order_sql = match sort_by {
        "downloads" => "ORDER BY download_count DESC, id DESC",
        "views" => "ORDER BY view_count DESC, id DESC",
        _ => "ORDER BY id DESC",
    };
    if !target.is_empty() && target != "all" {
        let sql = format!(
            "SELECT * FROM plugin_citem_items WHERE is_active = 1 AND target_app = ? {}",
            order_sql
        );
        Ok(sqlx::query_as::<_, CItemProduct>(&sql)
            .bind(target)
            .fetch_all(pool)
            .await?)
    } else {
        let sql = format!(
            "SELECT * FROM plugin_citem_items WHERE is_active = 1 {}",
            order_sql
        );
        Ok(sqlx::query_as::<_, CItemProduct>(&sql)
            .fetch_all(pool)
            .await?)
    }
}

pub async fn list_latest_active_items(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<CItemProduct>, AppError> {
    ensure_citem_schema(pool).await;
    Ok(sqlx::query_as::<_, CItemProduct>(
        "SELECT * FROM plugin_citem_items WHERE is_active = 1 ORDER BY id DESC LIMIT ?",
    )
    .bind(limit.clamp(1, 50))
    .fetch_all(pool)
    .await?)
}

pub async fn increment_view_count(pool: &SqlitePool, item_id: i64) {
    let _ = sqlx::query("UPDATE plugin_citem_items SET view_count = view_count + 1 WHERE id = ?")
        .bind(item_id)
        .execute(pool)
        .await;
}

pub async fn list_all_items(pool: &SqlitePool) -> Result<Vec<CItemProduct>, AppError> {
    ensure_citem_schema(pool).await;
    Ok(sqlx::query_as::<_, CItemProduct>(
        "SELECT * FROM plugin_citem_items ORDER BY id DESC",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn get_item_by_slug(
    pool: &SqlitePool,
    slug: &str,
) -> Result<Option<CItemProduct>, AppError> {
    ensure_citem_schema(pool).await;
    Ok(sqlx::query_as::<_, CItemProduct>(
        "SELECT * FROM plugin_citem_items WHERE slug = ? LIMIT 1",
    )
    .bind(slug)
    .fetch_optional(pool)
    .await?)
}

pub async fn get_item_by_id(
    pool: &SqlitePool,
    id: i64,
) -> Result<Option<CItemProduct>, AppError> {
    ensure_citem_schema(pool).await;
    Ok(sqlx::query_as::<_, CItemProduct>(
        "SELECT * FROM plugin_citem_items WHERE id = ? LIMIT 1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

#[allow(clippy::too_many_arguments)]
pub async fn save_item(
    pool: &SqlitePool,
    id: Option<i64>,
    slug: &str,
    title: &str,
    target_app: &str,
    price_cents: i64,
    polar_product_id: &str,
    demo_url: &str,
    thumbnail_url: &str,
    file_path: &str,
    file_name: &str,
    description_html: &str,
    download_days: i64,
    is_active: i64,
) -> Result<i64, AppError> {
    ensure_citem_schema(pool).await;
    let days = download_days.clamp(1, 3650);
    if let Some(item_id) = id.filter(|&x| x > 0) {
        sqlx::query(
            "UPDATE plugin_citem_items
             SET slug = ?, title = ?, target_app = ?, price_cents = ?, polar_product_id = ?,
                 demo_url = ?,
                 thumbnail_url = CASE WHEN ? != '' THEN ? ELSE thumbnail_url END,
                 file_path = CASE WHEN ? != '' THEN ? ELSE file_path END,
                 file_name = CASE WHEN ? != '' THEN ? ELSE file_name END,
                 description_html = ?, download_days = ?, is_active = ?
             WHERE id = ?",
        )
        .bind(slug)
        .bind(title)
        .bind(target_app)
        .bind(price_cents)
        .bind(polar_product_id)
        .bind(demo_url)
        .bind(thumbnail_url)
        .bind(thumbnail_url)
        .bind(file_path)
        .bind(file_path)
        .bind(file_name)
        .bind(file_name)
        .bind(description_html)
        .bind(days)
        .bind(is_active)
        .bind(item_id)
        .execute(pool)
        .await?;
        Ok(item_id)
    } else {
        let res = sqlx::query(
            "INSERT INTO plugin_citem_items
             (slug, title, target_app, price_cents, polar_product_id, demo_url, thumbnail_url, file_path, file_name, description_html, download_days, is_active)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(slug)
        .bind(title)
        .bind(target_app)
        .bind(price_cents)
        .bind(polar_product_id)
        .bind(demo_url)
        .bind(thumbnail_url)
        .bind(file_path)
        .bind(file_name)
        .bind(description_html)
        .bind(days)
        .bind(is_active)
        .execute(pool)
        .await?;
        Ok(res.last_insert_rowid())
    }
}

pub async fn delete_item(pool: &SqlitePool, id: i64) -> Result<(), AppError> {
    sqlx::query("DELETE FROM plugin_citem_items WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Returns active (non-expired) paid order access for this member & item.
pub async fn get_active_order_access(
    pool: &SqlitePool,
    member_id: i64,
    item_id: i64,
) -> Option<CItemOrderAccess> {
    if member_id <= 0 {
        return None;
    }
    ensure_citem_schema(pool).await;
    sqlx::query_as::<_, CItemOrderAccess>(
        "SELECT id, order_dl_count, expires_at
         FROM plugin_citem_orders
         WHERE member_id = ? AND item_id = ? AND status = 'paid'
           AND (expires_at = '' OR expires_at >= datetime('now'))
         ORDER BY id DESC LIMIT 1",
    )
    .bind(member_id)
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None)
}

pub async fn has_expired_order(pool: &SqlitePool, member_id: i64, item_id: i64) -> bool {
    if member_id <= 0 {
        return false;
    }
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT id FROM plugin_citem_orders
         WHERE member_id = ? AND item_id = ? AND status = 'paid'
           AND expires_at != '' AND expires_at < datetime('now')
         LIMIT 1",
    )
    .bind(member_id)
    .bind(item_id)
    .fetch_optional(pool)
    .await
    .unwrap_or(None);
    row.is_some()
}

pub async fn create_free_order(
    pool: &SqlitePool,
    member_id: i64,
    item_id: i64,
    buyer_email: &str,
    download_days: i64,
) -> Result<i64, AppError> {
    ensure_citem_schema(pool).await;
    if let Some(existing) = get_active_order_access(pool, member_id, item_id).await {
        return Ok(existing.id);
    }
    let days = download_days.clamp(1, 3650);
    let order_id = format!("free_{}_{}_{}", member_id, item_id, chrono::Utc::now().timestamp());
    let res = sqlx::query(
        "INSERT INTO plugin_citem_orders
         (member_id, item_id, amount_cents, payment_provider, provider_order_id, buyer_email, status, expires_at, order_dl_count)
         VALUES (?, ?, 0, 'free', ?, ?, 'paid', datetime('now', '+' || ? || ' days'), 0)",
    )
    .bind(member_id)
    .bind(item_id)
    .bind(order_id)
    .bind(buyer_email)
    .bind(days)
    .execute(pool)
    .await?;
    Ok(res.last_insert_rowid())
}

pub async fn create_pending_polar_order(
    pool: &SqlitePool,
    member_id: i64,
    item_id: i64,
    checkout_id: &str,
    buyer_email: &str,
    amount_cents: i64,
    download_days: i64,
) -> Result<(), AppError> {
    ensure_citem_schema(pool).await;
    let days = download_days.clamp(1, 3650);
    sqlx::query(
        "INSERT INTO plugin_citem_orders
         (member_id, item_id, amount_cents, payment_provider, provider_order_id, buyer_email, status, expires_at, order_dl_count)
         VALUES (?, ?, ?, 'polar', ?, ?, 'pending', datetime('now', '+' || ? || ' days'), 0)",
    )
    .bind(member_id)
    .bind(item_id)
    .bind(amount_cents)
    .bind(checkout_id)
    .bind(buyer_email)
    .bind(days)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn mark_citem_order_paid(
    pool: &SqlitePool,
    checkout_id: &str,
    buyer_email: &str,
    amount_cents: i64,
) -> Result<(), AppError> {
    if checkout_id.is_empty() {
        return Ok(());
    }
    ensure_citem_schema(pool).await;
    let _ = sqlx::query(
        "UPDATE plugin_citem_orders
         SET status = 'paid',
             buyer_email = CASE WHEN ? != '' THEN ? ELSE buyer_email END,
             amount_cents = CASE WHEN ? > 0 THEN ? ELSE amount_cents END,
             expires_at = CASE
                 WHEN expires_at = '' THEN datetime('now', '+30 days')
                 ELSE expires_at
             END
         WHERE provider_order_id = ?",
    )
    .bind(buyer_email)
    .bind(buyer_email)
    .bind(amount_cents)
    .bind(amount_cents)
    .bind(checkout_id)
    .execute(pool)
    .await;
    Ok(())
}

pub async fn list_member_purchased_items(
    pool: &SqlitePool,
    member_id: i64,
) -> Result<Vec<CItemPurchasedItem>, AppError> {
    ensure_citem_schema(pool).await;
    Ok(sqlx::query_as::<_, CItemPurchasedItem>(
        "SELECT i.id, i.slug, i.title, i.target_app, i.price_cents, i.file_name,
                o.id AS order_id, o.order_dl_count, o.expires_at,
                CASE WHEN o.expires_at != '' AND o.expires_at < datetime('now') THEN 1 ELSE 0 END AS is_expired,
                o.created_at AS purchased_at
         FROM plugin_citem_orders o
         INNER JOIN plugin_citem_items i ON i.id = o.item_id
         WHERE o.member_id = ? AND o.status = 'paid'
           AND o.id = (
               SELECT MAX(o2.id) FROM plugin_citem_orders o2
               WHERE o2.member_id = o.member_id AND o2.item_id = o.item_id AND o2.status = 'paid'
           )
         ORDER BY o.id DESC",
    )
    .bind(member_id)
    .fetch_all(pool)
    .await?)
}

pub async fn list_orders_filtered(
    pool: &SqlitePool,
    date_kst: Option<&str>,
    status_filter: Option<&str>,
    sort_by: &str,
    page: i64,
    per_page: i64,
) -> Result<(Vec<CItemOrderView>, i64), AppError> {
    ensure_citem_schema(pool).await;
    let mut conds: Vec<String> = Vec::new();
    let mut binds: Vec<String> = Vec::new();

    if let Some(d) = date_kst {
        let trimmed = d.trim();
        if !trimmed.is_empty() && trimmed != "all" {
            conds.push("date(o.created_at, '+9 hours') = ?".to_string());
            binds.push(trimmed.to_string());
        }
    }
    if let Some(st) = status_filter {
        let s = st.trim().to_lowercase();
        if s == "paid" || s == "pending" {
            conds.push("LOWER(o.status) = ?".to_string());
            binds.push(s);
        } else if s == "fail" || s == "failed" {
            conds.push("LOWER(o.status) IN ('fail', 'failed')".to_string());
        }
    }

    let where_sql = if conds.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conds.join(" AND "))
    };

    let order_sql = match sort_by {
        "status_asc" => "ORDER BY CASE LOWER(o.status) WHEN 'paid' THEN 1 WHEN 'pending' THEN 2 ELSE 3 END ASC, o.id DESC",
        "status_desc" => "ORDER BY CASE LOWER(o.status) WHEN 'fail' THEN 1 WHEN 'failed' THEN 1 WHEN 'pending' THEN 2 ELSE 3 END ASC, o.id DESC",
        _ => "ORDER BY o.id DESC",
    };

    let count_sql = format!("SELECT COUNT(*) FROM plugin_citem_orders o {}", where_sql);
    let mut count_q = sqlx::query_as::<_, (i64,)>(&count_sql);
    for b in &binds {
        count_q = count_q.bind(b);
    }
    let total: i64 = count_q.fetch_one(pool).await.map(|r| r.0).unwrap_or(0);

    let limit = per_page.clamp(1, 200);
    let offset = (page.max(1) - 1) * limit;

    let data_sql = format!(
        "SELECT o.id, o.member_id, o.item_id,
                COALESCE(i.title, '(삭제된 상품)') AS item_title,
                COALESCE(i.slug, '') AS item_slug,
                COALESCE(m.mb_name, m.mb_id, 'guest') AS buyer_name,
                o.buyer_email, o.amount_cents, o.payment_provider,
                o.provider_order_id, o.status, o.expires_at, o.order_dl_count,
                datetime(o.created_at, '+9 hours') AS created_at
         FROM plugin_citem_orders o
         LEFT JOIN plugin_citem_items i ON i.id = o.item_id
         LEFT JOIN members m ON m.id = o.member_id
         {}
         {}
         LIMIT ? OFFSET ?",
        where_sql, order_sql
    );
    let mut data_q = sqlx::query_as::<_, CItemOrderView>(&data_sql);
    for b in &binds {
        data_q = data_q.bind(b);
    }
    let rows = data_q.bind(limit).bind(offset).fetch_all(pool).await?;
    Ok((rows, total))
}

pub async fn list_recent_orders(
    pool: &SqlitePool,
    limit: i64,
) -> Result<Vec<CItemOrderView>, AppError> {
    ensure_citem_schema(pool).await;
    Ok(sqlx::query_as::<_, CItemOrderView>(
        "SELECT o.id, o.member_id, o.item_id,
                COALESCE(i.title, '(삭제된 상품)') AS item_title,
                COALESCE(i.slug, '') AS item_slug,
                COALESCE(m.mb_name, m.mb_id, 'guest') AS buyer_name,
                o.buyer_email, o.amount_cents, o.payment_provider,
                o.provider_order_id, o.status, o.expires_at, o.order_dl_count, o.created_at
         FROM plugin_citem_orders o
         LEFT JOIN plugin_citem_items i ON i.id = o.item_id
         LEFT JOIN members m ON m.id = o.member_id
         ORDER BY o.id DESC
         LIMIT ?",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

pub async fn record_download(pool: &SqlitePool, item_id: i64, order_id: Option<i64>) -> Result<(), AppError> {
    sqlx::query("UPDATE plugin_citem_items SET download_count = download_count + 1 WHERE id = ?")
        .bind(item_id)
        .execute(pool)
        .await?;
    if let Some(oid) = order_id {
        let _ = sqlx::query("UPDATE plugin_citem_orders SET order_dl_count = order_dl_count + 1 WHERE id = ?")
            .bind(oid)
            .execute(pool)
            .await;
    }
    Ok(())
}
