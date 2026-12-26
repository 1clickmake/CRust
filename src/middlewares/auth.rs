use crate::error::AppError;
use crate::i18n::LANG_COOKIE_NAME;
use crate::models::member::Member;
use crate::services::{auth_service, settings_service};
use crate::state::AppState;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::HeaderMap;
use axum_extra::extract::CookieJar;

#[derive(Debug, Clone)]
pub struct AuthContext {
    pub member: Option<Member>,
    pub session_id: Option<String>,
    pub csrf_token: String,
    pub client_ip: String,
    pub user_agent: String,
    pub lang_cookie: Option<String>,
    pub accept_lang: Option<String>,
    pub base_url: String,
    pub cookie_secure: bool,
}

impl AuthContext {
    pub fn level(&self) -> i64 {
        self.member.as_ref().map(|m| m.mb_level).unwrap_or(1)
    }

    pub fn is_admin(&self) -> bool {
        self.level() >= 10
    }

    pub fn require_member(&self) -> Result<&Member, AppError> {
        self.member
            .as_ref()
            .ok_or_else(|| AppError::Unauthorized(crate::i18n::tr_default("err.login_required", &[])))
    }

    pub fn require_admin(&self) -> Result<&Member, AppError> {
        let m = self.require_member()?;
        if m.mb_level < 10 {
            return Err(AppError::Forbidden(crate::i18n::tr_default("err.admin_only", &[])));
        }
        Ok(m)
    }

    pub fn verify_csrf(&self, provided: Option<&str>) -> Result<(), AppError> {
        match provided {
            Some(tok) if !tok.is_empty() && tok == self.csrf_token => Ok(()),
            _ => Err(AppError::Forbidden(crate::i18n::tr_default("err.invalid_csrf", &[]))),
        }
    }
}

pub fn extract_header_csrf(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("X-CSRF-Token")
        .or_else(|| headers.get("x-csrf-token"))
        .and_then(|v| v.to_str().ok())
}

pub fn ensure_csrf_cookie(auth: &AuthContext, jar: CookieJar) -> (CookieJar, String) {
    if auth.member.is_some() || !auth.csrf_token.is_empty() {
        return (jar, auth.csrf_token.clone());
    }
    let token = auth_service::generate_random_token();
    let cookie = axum_extra::extract::cookie::Cookie::build(("rb_guest_csrf", token.clone()))
        .path("/")
        .http_only(true)
        .secure(auth.cookie_secure)
        .same_site(axum_extra::extract::cookie::SameSite::Lax)
        .build();
    (jar.add(cookie), token)
}

pub fn extract_client_ip(
    peer: Option<std::net::SocketAddr>,
    headers: &axum::http::HeaderMap,
    trusted_proxies: &[String],
) -> String {
    let peer_ip = peer.map(|a| a.ip());
    let is_trusted_peer = match peer_ip {
        Some(ip) => {
            ip.is_loopback()
                || trusted_proxies
                    .iter()
                    .any(|p| p.trim().parse::<std::net::IpAddr>().map(|tp| tp == ip).unwrap_or(false))
        }
        None => false,
    };
    if is_trusted_peer {
        if let Some(v) = headers.get("x-real-ip").and_then(|v| v.to_str().ok()) {
            let f = v.trim();
            if f.parse::<std::net::IpAddr>().is_ok() {
                return f.to_string();
            }
        }
        if let Some(v) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()) {
            if let Some(last) = v.rsplit(',').next() {
                let f = last.trim();
                if f.parse::<std::net::IpAddr>().is_ok() {
                    return f.to_string();
                }
            }
        }
    }
    peer_ip.map(|ip| ip.to_string()).unwrap_or_else(|| "127.0.0.1".to_string())
}

pub fn effective_cookie_secure(state: &AppState, headers: &axum::http::HeaderMap) -> bool {
    if !state.config.security.cookie_secure {
        return false;
    }
    let proto_https = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false);
    if !proto_https {
        if let Some(host) = headers.get("host").and_then(|v| v.to_str().ok()) {
            let h = host.split(':').next().unwrap_or("").trim();
            if h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" {
                return false;
            }
        }
    }
    true
}

impl FromRequestParts<AppState> for AuthContext {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let jar = CookieJar::from_headers(&parts.headers);
        let session_cookie = jar
            .get(&state.config.security.session_cookie_name)
            .map(|c| c.value().to_string());

        let peer = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| c.0);
        let client_ip = extract_client_ip(peer, &parts.headers, &state.config.security.trusted_proxies);

        let user_agent = parts
            .headers
            .get("user-agent")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("Unknown")
            .chars()
            .take(200)
            .collect();

        let lang_cookie = jar
            .get(LANG_COOKIE_NAME)
            .map(|c| c.value().to_string());
        let accept_lang = parts
            .headers
            .get("accept-language")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());
        let base_url = crate::handlers::web::seo::resolve_base_url(&parts.headers, state);
        let cookie_secure = effective_cookie_secure(state, &parts.headers);

        if let Some(sid) = session_cookie {
            if let Some((member, csrf_token)) =
                auth_service::get_session_member(&state.db, &sid).await
            {
                let is_admin_recovery =
                    member.mb_level >= 10 && parts.uri.path().starts_with("/admin");
                if !is_admin_recovery {
                    check_ip_access(&state.db, &client_ip).await?;
                }
                return Ok(Self {
                    member: Some(member),
                    session_id: Some(sid),
                    csrf_token,
                    client_ip,
                    user_agent,
                    lang_cookie,
                    accept_lang,
                    base_url,
                    cookie_secure,
                });
            }
        }

        check_ip_access(&state.db, &client_ip).await?;

        // Guest fallback CSRF cookie
        let guest_csrf = jar
            .get("rb_guest_csrf")
            .map(|c| c.value().to_string())
            .unwrap_or_default();

        Ok(Self {
            member: None,
            session_id: None,
            csrf_token: guest_csrf,
            client_ip,
            user_agent,
            lang_cookie,
            accept_lang,
            base_url,
            cookie_secure,
        })
    }
}

async fn check_ip_access(pool: &sqlx::SqlitePool, client_ip: &str) -> Result<(), AppError> {
    let settings = settings_service::load_all(pool).await;
    if !settings.possible_ip.trim().is_empty()
        && !settings_service::ip_matches_list(&settings.possible_ip, client_ip)
    {
        return Err(AppError::Forbidden(
            "Access denied from this IP address.".into(),
        ));
    }
    if !settings.intercept_ip.trim().is_empty()
        && settings_service::ip_matches_list(&settings.intercept_ip, client_ip)
    {
        return Err(AppError::Forbidden(
            "Access blocked by administrator.".into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    #[test]
    fn extract_client_ip_trusts_only_configured_proxies() {
        let trusted = vec!["127.0.0.1".to_string(), "::1".to_string()];
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", HeaderValue::from_static("9.9.9.9, 203.0.113.5"));

        // Untrusted public peer cannot spoof XFF
        let pub_peer: std::net::SocketAddr = "198.51.100.10:12345".parse().unwrap();
        assert_eq!(extract_client_ip(Some(pub_peer), &h, &trusted), "198.51.100.10");

        // Trusted loopback uses last XFF hop
        let loop_peer: std::net::SocketAddr = "127.0.0.1:44321".parse().unwrap();
        assert_eq!(extract_client_ip(Some(loop_peer), &h, &trusted), "203.0.113.5");

        // Trusted loopback prefers X-Real-IP
        h.insert("x-real-ip", HeaderValue::from_static("192.0.2.77"));
        assert_eq!(extract_client_ip(Some(loop_peer), &h, &trusted), "192.0.2.77");
    }
}
