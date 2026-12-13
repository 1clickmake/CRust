use crate::error::AppError;
use crate::services::seo_service;
use crate::state::AppState;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;

pub fn resolve_base_url_from_parts(
    public_base_url: &str,
    server_host: &str,
    server_port: u16,
    headers: &HeaderMap,
) -> String {
    let fixed = public_base_url.trim().trim_end_matches('/');
    if !fixed.is_empty() && (fixed.starts_with("https://") || fixed.starts_with("http://")) {
        return fixed.to_string();
    }
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.split(',').next().unwrap_or(s).trim())
        .filter(|s| *s == "http" || *s == "https")
        .unwrap_or("http");

    let host_header = headers
        .get("host")
        .and_then(|v| v.to_str().ok());

    if let Some(host) = host_header {
        let clean_host = host.trim();
        if !clean_host.is_empty()
            && !clean_host.chars().any(|c| c.is_whitespace() || matches!(c, '/' | '\\' | '@' | '?' | '#'))
        {
            return format!("{}://{}", proto, clean_host);
        }
    }
    format!("http://{}:{}", server_host, server_port)
}

pub fn resolve_base_url(headers: &HeaderMap, state: &AppState) -> String {
    resolve_base_url_from_parts(
        &state.config.security.public_base_url,
        &state.config.server.host,
        state.config.server.port,
        headers,
    )
}

pub fn resolve_public_origin(headers: &HeaderMap, state: &AppState) -> Result<String, AppError> {
    if !state.config.server.dev_mode && state.config.security.public_base_url.trim().is_empty() {
        return Err(AppError::BadRequest(
            "This action requires security.public_base_url to be configured in production mode.".into(),
        ));
    }
    Ok(resolve_base_url(headers, state))
}

pub async fn robots_txt(State(state): State<AppState>, headers: HeaderMap) -> impl IntoResponse {
    let base = resolve_base_url(&headers, &state);
    let body = seo_service::build_robots_txt(&base);
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body,
    )
}

pub async fn sitemap_xml(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AppError> {
    let base = resolve_base_url(&headers, &state);
    let xml = seo_service::build_sitemap_xml(&state.db, &base).await?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        xml,
    ))
}

pub async fn rss_feed(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AppError> {
    let base = resolve_base_url(&headers, &state);
    let xml = seo_service::build_rss_xml(&state.db, &base).await?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/rss+xml; charset=utf-8")],
        xml,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    #[test]
    fn resolve_base_url_prefers_public_base_url_and_blocks_host_injection() {
        let mut h = HeaderMap::new();
        h.insert("host", HeaderValue::from_static("evil.attacker.com"));
        h.insert("x-forwarded-proto", HeaderValue::from_static("http"));

        assert_eq!(
            resolve_base_url_from_parts("https://forum.cmake.work/", "127.0.0.1", 3000, &h),
            "https://forum.cmake.work"
        );

        let mut bad_h = HeaderMap::new();
        bad_h.insert("host", HeaderValue::from_static("evil.com@good.com/path"));
        assert_eq!(
            resolve_base_url_from_parts("", "127.0.0.1", 3000, &bad_h),
            "http://127.0.0.1:3000"
        );
    }
}
