use axum::{
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Form,
    Json,
};
use axum_extra::extract::cookie::CookieJar;
use minijinja::context;
use serde::Deserialize;
use serde_json::json;
use tokio::fs;
use uuid::Uuid;

use crate::error::AppError;
use crate::handlers::web::build_base_context;
use crate::middlewares::auth::{ensure_csrf_cookie, AuthContext};
use crate::services::{board_service, citem_service, payment_service};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct CItemListQuery {
    pub target: Option<String>,
    pub sort: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CItemOrderForm {
    pub csrf_token: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AdminCItemQuery {
    pub edit_id: Option<i64>,
    pub saved: Option<String>,
    pub date: Option<String>,
    pub status: Option<String>,
    pub sort: Option<String>,
    pub page: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct AdminDeleteForm {
    pub csrf_token: Option<String>,
}

fn infer_origin(headers: &HeaderMap, state: &AppState) -> String {
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get("host"))
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("{}:{}", state.config.server.host, state.config.server.port));
    format!("{}://{}", proto, host)
}

fn sanitize_slug(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else if c.is_whitespace() {
                '-'
            } else {
                '\0'
            }
        })
        .filter(|&c| c != '\0')
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed
    }
}

pub async fn citem_list_page(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<CItemListQuery>,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem Market is not enabled.".into()));
    }
    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;
    let target = q.target.as_deref().unwrap_or("all");
    let sort_by = q.sort.as_deref().unwrap_or("latest");
    let items = citem_service::list_active_items(&state.db, Some(target), sort_by).await?;

    let tpl = crate::services::theme_service::resolve_template(&theme, "citem/list.html");
    let html = state.render_template(
        &tpl,
        context! {
            items => items,
            active_target => target,
            sort_by => sort_by,
            page_title => "CItem Market",
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn citem_detail_page(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(slug): Path<String>,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem Market is not enabled.".into()));
    }
    let mut item = citem_service::get_item_by_slug(&state.db, &slug)
        .await?
        .ok_or_else(|| AppError::NotFound("Item not found.".into()))?;
    citem_service::increment_view_count(&state.db, item.id).await;
    item.view_count += 1;

    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;

    let access = if let Some(m) = &auth.member {
        citem_service::get_active_order_access(&state.db, m.id, item.id).await
    } else {
        None
    };
    let purchased = access.is_some();
    let already_downloaded = access.as_ref().map(|a| a.order_dl_count > 0).unwrap_or(false);
    let expires_at = access.as_ref().map(|a| a.expires_at.clone()).unwrap_or_default();
    let expired_before = if !purchased {
        if let Some(m) = &auth.member {
            citem_service::has_expired_order(&state.db, m.id, item.id).await
        } else {
            false
        }
    } else {
        false
    };

    let tpl = crate::services::theme_service::resolve_template(&theme, "citem/detail.html");
    let html = state.render_template(
        &tpl,
        context! {
            item => item,
            purchased => purchased,
            already_downloaded => already_downloaded,
            expires_at => expires_at,
            expired_before => expired_before,
            page_title => item.title,
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn citem_order_submit(
    State(state): State<AppState>,
    auth: AuthContext,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Form(form): Form<CItemOrderForm>,
) -> Result<Response, AppError> {
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem Market is not enabled.".into()));
    }
    let Some(member) = auth.member.as_ref() else {
        return Ok(Redirect::to(&format!("/member/login?next=/citem/{}", slug)).into_response());
    };
    auth.verify_csrf(form.csrf_token.as_deref())?;

    let mut item = citem_service::get_item_by_slug(&state.db, &slug)
        .await?
        .ok_or_else(|| AppError::NotFound("Item not found.".into()))?;
    citem_service::increment_view_count(&state.db, item.id).await;
    item.view_count += 1;

    if citem_service::get_active_order_access(&state.db, member.id, item.id).await.is_some() {
        return Ok(Redirect::to("/mypage/citem").into_response());
    }

    if item.price_cents <= 0 {
        citem_service::create_free_order(&state.db, member.id, item.id, &member.mb_email, item.download_days).await?;
        return Ok(Redirect::to("/mypage/citem?ordered=1").into_response());
    }

    let checkout_url = create_citem_polar_checkout_url(&state, &headers, member, &item).await?;
    Ok(Redirect::to(&checkout_url).into_response())
}

async fn create_citem_polar_checkout_url(
    state: &AppState,
    headers: &HeaderMap,
    member: &crate::models::member::Member,
    item: &citem_service::CItemProduct,
) -> Result<String, AppError> {
    let cfg = payment_service::load_config(&state.db).await;
    if !cfg.polar_enabled || cfg.polar_access_token.is_empty() {
        return Err(AppError::BadRequest("Polar payment is not configured by admin.".into()));
    }
    let product_id = if !cfg.coffee_product_id.trim().is_empty() {
        cfg.coffee_product_id.trim()
    } else {
        item.polar_product_id.trim()
    };
    if product_id.is_empty() {
        return Err(AppError::BadRequest("Sponsor/결제 설정에 Polar Product ID가 설정되어 있지 않습니다.".into()));
    }

    let origin = infer_origin(headers, state);
    let success_url = format!("{}/mypage/citem?paid=1", origin);
    let meta = json!({
        "product_key": format!("citem:{}", item.id),
        "citem_id": item.id,
        "member_id": member.id,
        "mb_id": member.mb_id,
    });

    let (checkout_id, checkout_url) = payment_service::create_polar_checkout(
        &cfg,
        product_id,
        item.price_cents,
        &member.mb_email,
        &success_url,
        &origin,
        meta,
    )
    .await?;

    citem_service::create_pending_polar_order(
        &state.db,
        member.id,
        item.id,
        &checkout_id,
        &member.mb_email,
        item.price_cents,
        item.download_days,
    )
    .await?;

    Ok(checkout_url)
}

pub async fn api_citem_checkout(
    State(state): State<AppState>,
    auth: AuthContext,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Response {
    if !citem_service::is_citem_enabled(&state.db).await {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "success": false, "error": "CItem Market is not enabled." })),
        )
            .into_response();
    }
    let Some(member) = auth.member.as_ref() else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "success": false,
                "error": "로그인이 필요합니다.",
                "login_url": format!("/member/login?next=/citem/{}", slug),
            })),
        )
            .into_response();
    };
    let csrf_token = headers
        .get("x-csrf-token")
        .and_then(|v| v.to_str().ok());
    if auth.verify_csrf(csrf_token).is_err() {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "success": false, "error": "보안 토큰이 만료되었습니다. 페이지를 새로고침해 주세요." })),
        )
            .into_response();
    }

    let item = match citem_service::get_item_by_slug(&state.db, &slug).await {
        Ok(Some(it)) => it,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "success": false, "error": "Item not found." })),
            )
                .into_response();
        }
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": e.to_string() })),
            )
                .into_response();
        }
    };

    if citem_service::get_active_order_access(&state.db, member.id, item.id)
        .await
        .is_some()
    {
        return (
            StatusCode::OK,
            Json(json!({
                "success": true,
                "already_purchased": true,
                "redirect_url": "/mypage/citem",
            })),
        )
            .into_response();
    }

    if item.price_cents <= 0 {
        if let Err(e) = citem_service::create_free_order(
            &state.db,
            member.id,
            item.id,
            &member.mb_email,
            item.download_days,
        )
        .await
        {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "success": false, "error": e.to_string() })),
            )
                .into_response();
        }
        return (
            StatusCode::OK,
            Json(json!({
                "success": true,
                "free": true,
                "redirect_url": "/mypage/citem?ordered=1",
            })),
        )
            .into_response();
    }

    match create_citem_polar_checkout_url(&state, &headers, member, &item).await {
        Ok(checkout_url) => (
            StatusCode::OK,
            Json(json!({
                "success": true,
                "checkout_url": checkout_url,
            })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "success": false,
                "error": e.to_string(),
            })),
        )
            .into_response(),
    }
}

pub async fn citem_my_page(
    State(state): State<AppState>,
    auth: AuthContext,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem Market is not enabled.".into()));
    }
    let member = auth.require_member()?;
    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;
    let items = citem_service::list_member_purchased_items(&state.db, member.id).await?;

    let tpl = crate::services::theme_service::resolve_template(&theme, "citem/my.html");
    let html = state.render_template(
        &tpl,
        context! {
            items => items,
            page_title => "My Purchased Items",
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn citem_download(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(item_id): Path<i64>,
) -> Result<Response, AppError> {
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem Market is not enabled.".into()));
    }
    let member = auth.require_member()?;
    let item = citem_service::get_item_by_id(&state.db, item_id)
        .await?
        .ok_or_else(|| AppError::NotFound("Item not found.".into()))?;

    let mut access = citem_service::get_active_order_access(&state.db, member.id, item.id).await;
    if access.is_none() && item.price_cents <= 0 {
        let oid = citem_service::create_free_order(
            &state.db,
            member.id,
            item.id,
            &member.mb_email,
            item.download_days,
        )
        .await?;
        access = Some(citem_service::CItemOrderAccess {
            id: oid,
            order_dl_count: 0,
            expires_at: String::new(),
        });
    }

    let is_admin = member.mb_level >= 10;
    if access.is_none() && !is_admin {
        return Err(AppError::Forbidden(
            "유효한 구매 내역이 없거나 다운로드 기간이 만료되었습니다. 새로 구매해 주세요.".into(),
        ));
    }

    if item.file_path.is_empty() {
        return Err(AppError::NotFound("No downloadable file attached.".into()));
    }

    let bytes = fs::read(&item.file_path)
        .await
        .map_err(|_| AppError::NotFound("File missing on server.".into()))?;
    let _ = citem_service::record_download(&state.db, item.id, access.map(|a| a.id)).await;

    let dl_name = if item.file_name.is_empty() {
        format!("{}.zip", item.slug)
    } else {
        item.file_name.replace(['"', '\r', '\n'], "")
    };

    Ok(Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{}\"", dl_name),
        )
        .body(Body::from(bytes))
        .unwrap())
}

pub async fn admin_citem_page(
    State(state): State<AppState>,
    auth: AuthContext,
    Query(q): Query<AdminCItemQuery>,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    let _admin = auth.require_admin()?;
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem plugin is not enabled. Enable it in /admin/plugins.".into()));
    }
    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (_theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;
    let items = citem_service::list_all_items(&state.db).await?;
    let today_kst = (chrono::Utc::now() + chrono::Duration::hours(9))
        .format("%Y-%m-%d")
        .to_string();
    let filter_date = q
        .date
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or(&today_kst)
        .to_string();
    let filter_status = q
        .status
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("all")
        .to_string();
    let sort_by = q
        .sort
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .unwrap_or("latest")
        .to_string();
    let page = q.page.unwrap_or(1).max(1);
    let per_page: i64 = 20;
    let (orders, total_orders) = citem_service::list_orders_filtered(
        &state.db,
        if filter_date == "all" { None } else { Some(filter_date.as_str()) },
        if filter_status == "all" { None } else { Some(filter_status.as_str()) },
        &sort_by,
        page,
        per_page,
    )
    .await?;
    let total_pages = ((total_orders + per_page - 1) / per_page).max(1);
    let edit_item = if let Some(eid) = q.edit_id {
        citem_service::get_item_by_id(&state.db, eid).await?
    } else {
        None
    };

    let pay_cfg = payment_service::load_config(&state.db).await;
    let polar_ready = pay_cfg.polar_enabled
        && !pay_cfg.polar_access_token.trim().is_empty()
        && !pay_cfg.coffee_product_id.trim().is_empty();
    let paypal_ready = pay_cfg.paypal_enabled
        && !pay_cfg.paypal_client_id.trim().is_empty()
        && !pay_cfg.paypal_client_secret.trim().is_empty();
    let payment_ready = polar_ready || paypal_ready;

    let html = state.render_template(
        "admin/citem.html",
        context! {
            items => items,
            orders => orders,
            total_orders => total_orders,
            page => page,
            total_pages => total_pages,
            filter_date => filter_date,
            today_kst => today_kst,
            filter_status => filter_status,
            sort_by => sort_by,
            edit_item => edit_item,
            polar_ready => polar_ready,
            paypal_ready => paypal_ready,
            payment_ready => payment_ready,
            saved => q.saved.as_deref().unwrap_or("") == "1",
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn admin_citem_save(
    State(state): State<AppState>,
    auth: AuthContext,
    mut multipart: Multipart,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    if !citem_service::is_citem_enabled(&state.db).await {
        return Err(AppError::NotFound("CItem plugin is not enabled.".into()));
    }

    let mut csrf_token = String::new();
    let mut id_val: Option<i64> = None;
    let mut title = String::new();
    let mut slug = String::new();
    let mut target_app = "CRust".to_string();
    let mut price_usd: f64 = 0.0;
    let mut download_days: i64 = 30;
    let mut polar_product_id = String::new();
    let mut demo_url = String::new();
    let mut description_html = String::new();
    let mut is_active: i64 = 1;
    let mut thumb_url = String::new();
    let mut saved_file_path = String::new();
    let mut saved_file_name = String::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(e.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();
        match name.as_str() {
            "csrf_token" => csrf_token = field.text().await.unwrap_or_default(),
            "id" => id_val = field.text().await.unwrap_or_default().trim().parse::<i64>().ok(),
            "title" => title = field.text().await.unwrap_or_default().trim().to_string(),
            "slug" => slug = field.text().await.unwrap_or_default(),
            "target_app" => target_app = field.text().await.unwrap_or_else(|_| "CRust".to_string()),
            "price_usd" => price_usd = field.text().await.unwrap_or_default().trim().parse::<f64>().unwrap_or(0.0),
            "download_days" => download_days = field.text().await.unwrap_or_default().trim().parse::<i64>().unwrap_or(30),
            "polar_product_id" => polar_product_id = field.text().await.unwrap_or_default().trim().to_string(),
            "demo_url" => demo_url = field.text().await.unwrap_or_default().trim().to_string(),
            "description_html" => description_html = field.text().await.unwrap_or_default(),
            "is_active" => is_active = if field.text().await.unwrap_or_default() == "1" { 1 } else { 0 },
            "thumbnail" => {
                let fname = field.file_name().unwrap_or("").to_string();
                let data = field.bytes().await.unwrap_or_default();
                if !fname.is_empty() && !data.is_empty() {
                    let ext = std::path::Path::new(&fname)
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("png")
                        .to_lowercase();
                    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif") {
                        fs::create_dir_all("static/uploads/citem").await?;
                        let out_name = format!("{}.{}", Uuid::new_v4(), ext);
                        fs::write(format!("static/uploads/citem/{}", out_name), &data).await?;
                        thumb_url = format!("/static/uploads/citem/{}", out_name);
                    }
                }
            }
            "package_file" => {
                let fname = field.file_name().unwrap_or("").to_string();
                let data = field.bytes().await.unwrap_or_default();
                if !fname.is_empty() && !data.is_empty() {
                    let safe_fname = std::path::Path::new(&fname)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("package.zip")
                        .to_string();
                    fs::create_dir_all("uploads/citem_files").await?;
                    let path = format!("uploads/citem_files/{}_{}", Uuid::new_v4(), safe_fname);
                    fs::write(&path, &data).await?;
                    saved_file_path = path;
                    saved_file_name = safe_fname;
                }
            }
            _ => {}
        }
    }

    auth.verify_csrf(Some(&csrf_token))?;
    if title.is_empty() {
        return Err(AppError::BadRequest("Title is required.".into()));
    }

    let final_slug = sanitize_slug(
        if slug.trim().is_empty() { &title } else { &slug },
        &format!("item-{}", Uuid::new_v4().simple()),
    );
    let clean_desc = board_service::sanitize_editor_html(&description_html);
    let price_cents = (price_usd.max(0.0) * 100.0).round() as i64;
    let pay_cfg = payment_service::load_config(&state.db).await;
    let polar_ready = pay_cfg.polar_enabled
        && !pay_cfg.polar_access_token.trim().is_empty()
        && !pay_cfg.coffee_product_id.trim().is_empty();
    let paypal_ready = pay_cfg.paypal_enabled
        && !pay_cfg.paypal_client_id.trim().is_empty()
        && !pay_cfg.paypal_client_secret.trim().is_empty();
    if price_cents > 0 && !polar_ready && !paypal_ready {
        return Err(AppError::BadRequest(
            "유료 상품(0 초과 금액)을 등록하려면 먼저 Sponsor 플러그인 설정에서 Polar 또는 PayPal 결제 설정을 완료해 주세요.".into(),
        ));
    }
    if polar_product_id.trim().is_empty() && !pay_cfg.coffee_product_id.trim().is_empty() {
        polar_product_id = pay_cfg.coffee_product_id.trim().to_string();
    }

    citem_service::save_item(
        &state.db,
        id_val,
        &final_slug,
        &title,
        target_app.trim(),
        price_cents,
        &polar_product_id,
        &demo_url,
        &thumb_url,
        &saved_file_path,
        &saved_file_name,
        &clean_desc,
        download_days,
        is_active,
    )
    .await?;

    Ok(Redirect::to("/admin/citem?saved=1"))
}

pub async fn admin_citem_delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<i64>,
    Form(form): Form<AdminDeleteForm>,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    auth.verify_csrf(form.csrf_token.as_deref())?;
    citem_service::delete_item(&state.db, id).await?;
    Ok(Redirect::to("/admin/citem"))
}
