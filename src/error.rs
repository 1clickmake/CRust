use axum::extract::Request;
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub enum AppError {
    BadRequest(String),
    Unauthorized(String),
    Forbidden(String),
    NotFound(String),
    Internal(String),
    ApiError(StatusCode, String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::BadRequest(m) => write!(f, "BadRequest: {}", m),
            AppError::Unauthorized(m) => write!(f, "Unauthorized: {}", m),
            AppError::Forbidden(m) => write!(f, "Forbidden: {}", m),
            AppError::NotFound(m) => write!(f, "NotFound: {}", m),
            AppError::Internal(m) => write!(f, "Internal: {}", m),
            AppError::ApiError(c, m) => write!(f, "ApiError({}): {}", c, m),
        }
    }
}

impl std::error::Error for AppError {}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        match self {
            AppError::ApiError(status, msg) => {
                (status, Json(json!({ "error": msg }))).into_response()
            }
            AppError::BadRequest(msg) => {
                render_error_page(StatusCode::BAD_REQUEST, "Bad Request", &msg)
            }
            AppError::Unauthorized(msg) => {
                render_error_page(StatusCode::UNAUTHORIZED, "Authentication Required", &msg)
            }
            AppError::Forbidden(msg) => {
                render_error_page(StatusCode::FORBIDDEN, "Access Denied", &msg)
            }
            AppError::NotFound(msg) => {
                render_error_page(StatusCode::NOT_FOUND, "Page Not Found", &msg)
            }
            AppError::Internal(msg) => {
                tracing::error!("Internal server error: {}", msg);
                render_error_page(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal Server Error",
                    &msg,
                )
            }
        }
    }
}

/// Fallback handler for unmatched routes (404).
pub async fn fallback_handler(req: Request) -> Response {
    let path = req.uri().path();
    if path.starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "The requested API endpoint was not found." })),
        )
            .into_response();
    }
    render_error_page(
        StatusCode::NOT_FOUND,
        "Page Not Found",
        "The page you are looking for does not exist or may have been moved.",
    )
}

/// Middleware that wraps non-HTML, non-JSON 4xx/5xx framework responses (e.g., 405, 413, 422, static 404)
/// into the unified English error page or JSON API error.
pub async fn error_page_middleware(req: Request, next: Next) -> Response {
    let is_api = req.uri().path().starts_with("/api/");
    let res = next.run(req).await;
    let status = res.status();

    if !status.is_client_error() && !status.is_server_error() {
        return res;
    }

    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    // Already rendered as HTML error page or JSON API response
    if content_type.contains("text/html") || content_type.contains("application/json") {
        return res;
    }

    let (title, default_msg) = status_title_and_message(status);
    if is_api {
        return (status, Json(json!({ "error": default_msg }))).into_response();
    }

    render_error_page(status, title, default_msg)
}

fn status_title_and_message(status: StatusCode) -> (&'static str, &'static str) {
    match status {
        StatusCode::BAD_REQUEST => ("Bad Request", "The request could not be understood due to invalid syntax or parameters."),
        StatusCode::UNAUTHORIZED => ("Authentication Required", "Please sign in to access this page."),
        StatusCode::FORBIDDEN => ("Access Denied", "You do not have permission to access this resource."),
        StatusCode::NOT_FOUND => ("Page Not Found", "The page you are looking for does not exist or may have been moved."),
        StatusCode::METHOD_NOT_ALLOWED => ("Method Not Allowed", "The HTTP method used is not supported for this endpoint."),
        StatusCode::PAYLOAD_TOO_LARGE => ("Payload Too Large", "The uploaded file or request body exceeds the maximum allowed size."),
        StatusCode::UNPROCESSABLE_ENTITY => ("Unprocessable Request", "The submitted form or request data could not be processed."),
        StatusCode::TOO_MANY_REQUESTS => ("Too Many Requests", "You have sent too many requests in a short period. Please try again shortly."),
        _ if status.is_server_error() => ("Internal Server Error", "An unexpected server error occurred. Please try again later."),
        _ => ("Request Error", "An error occurred while processing your request."),
    }
}

fn normalize_error_message(status: StatusCode, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return status_title_and_message(status).1.to_string();
    }

    // Map common Korean internal messages to natural English
    let mapped = match trimmed {
        m if m.contains("로그인이 필요") => Some("Please sign in to use this feature."),
        m if m.contains("아이디 또는 비밀번호가 일치하지") => Some("Invalid username or password."),
        m if m.contains("연결된 회원 계정을 찾을 수 없") => Some("No linked member account was found."),
        m if m.contains("CSRF") || m.contains("보안 토큰") => Some("Invalid security token (CSRF). Please refresh the page and try again."),
        m if m.contains("현재 비밀번호가 일치하지") => Some("Your current password is incorrect."),
        m if m.contains("이미 사용 중인 이메일") => Some("This email address is already in use."),
        m if m.contains("이미 사용 중인 페이지 슬러그") => Some("This page slug is already in use."),
        m if m.contains("보유 포인트가 부족") => Some("You do not have enough points."),
        m if m.contains("게시글을 찾을 수 없") => Some("The requested post could not be found."),
        m if m.contains("댓글을 찾을 수 없") => Some("The requested comment could not be found."),
        m if m.contains("존재하지 않는 게시판") => Some("The requested board does not exist."),
        m if m.contains("존재하지 않는 회원") => Some("The requested member does not exist."),
        m if m.contains("존재하지 않거나 삭제된 파일") || m.contains("디스크에서 파일을 찾을 수 없") => Some("The requested file does not exist or has been removed."),
        m if m.contains("이미지를 찾을 수 없") => Some("The requested image could not be found."),
        m if m.contains("해당 페이지를 찾을 수 없") || m.contains("요청하신 페이지를 찾을 수 없") => Some("The requested page could not be found."),
        m if m.contains("수정할 게시판을 찾을 수 없") => Some("The board to update could not be found."),
        m if m.contains("설치된 플러그인을 찾을 수 없") => Some("The installed plugin could not be found."),
        m if m.contains("지원하지 않는 소셜 로그인") => Some("This social login provider is not supported."),
        m if m.contains("기본 필수 약관 페이지는 삭제할 수 없") => Some("Required default policy pages cannot be deleted."),
        m if m.contains("접근할 수 없는 경로") || m.contains("권한이 없") => Some("You do not have permission to perform this action."),
        m if m.contains("유효하지 않은 페이지 주소") => Some("Invalid page URL."),
        m if m.contains("유효하지 않은 슬러그") => Some("Invalid slug format. Only letters, numbers, '-' and '_' are allowed."),
        m if m.contains("유효하지 않은 플러그인 ID") => Some("Invalid plugin ID."),
        m if m.contains("유효하지 않은 테마 이름") => Some("Invalid theme name."),
        m if m.contains("테마 에셋을 찾을 수 없") => Some("The requested theme asset could not be found."),
        m if m.contains("보안 상태값(state)") => Some("Missing OAuth security state parameter."),
        m if m.contains("인증 코드(code)") => Some("Missing OAuth authorization code."),
        m if m.contains("세션 상태 쿠키가 만료") => Some("Your OAuth session cookie has expired. Please try again."),
        _ => None,
    };

    if let Some(en) = mapped {
        return en.to_string();
    }

    // If default site language is English and the message contains non-ASCII characters,
    // fall back to a clean English description for the status code.
    if crate::i18n::current_default_lang() == "en" && !trimmed.is_ascii() {
        return status_title_and_message(status).1.to_string();
    }

    trimmed.to_string()
}

pub fn render_error_page(status: StatusCode, title: &str, msg: &str) -> Response {
    let clean_msg = normalize_error_message(status, msg);
    let escaped_title = ammonia::clean_text(title);
    let escaped_msg = ammonia::clean_text(&clean_msg);
    let code = status.as_u16();

    let (accent, accent_soft, badge_text) = if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        ("#f59e0b", "rgba(245, 158, 11, 0.16)", "Access Notice")
    } else if status.is_server_error() {
        ("#f43f5e", "rgba(244, 63, 94, 0.16)", "Server Error")
    } else {
        ("#60a5fa", "rgba(96, 165, 250, 0.16)", "Navigation Notice")
    };

    let login_btn = if status == StatusCode::UNAUTHORIZED {
        r#"<a href="/member/login" class="btn btn-accent">Sign In</a>"#
    } else {
        ""
    };

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>{code} {title} - CRust</title>
<style>
  :root {{
    color-scheme: dark;
  }}
  * {{
    box-sizing: border-box;
  }}
  body {{
    font-family: "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    background:
      radial-gradient(circle at 18% 20%, rgba(99, 102, 241, 0.18), transparent 42%),
      radial-gradient(circle at 82% 80%, rgba(56, 189, 248, 0.14), transparent 45%),
      #090d1a;
    color: #f8fafc;
    display: flex;
    align-items: center;
    justify-content: center;
    min-height: 100vh;
    margin: 0;
    padding: 24px;
  }}
  .card {{
    position: relative;
    max-width: 480px;
    width: 100%;
    background: rgba(15, 23, 42, 0.78);
    backdrop-filter: blur(18px);
    -webkit-backdrop-filter: blur(18px);
    border: 1px solid rgba(148, 163, 184, 0.18);
    border-radius: 22px;
    padding: 40px 32px 34px;
    text-align: center;
    box-shadow: 0 28px 64px rgba(2, 6, 23, 0.65), inset 0 1px 0 rgba(255, 255, 255, 0.06);
  }}
  .badge {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 5px 12px;
    border-radius: 999px;
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: {accent};
    background: {accent_soft};
    border: 1px solid rgba(255, 255, 255, 0.08);
    margin-bottom: 18px;
  }}
  .code {{
    font-size: 64px;
    line-height: 1;
    font-weight: 800;
    letter-spacing: -0.04em;
    background: linear-gradient(135deg, #f8fafc 20%, {accent} 100%);
    -webkit-background-clip: text;
    background-clip: text;
    color: transparent;
    margin-bottom: 12px;
  }}
  h1 {{
    font-size: 22px;
    font-weight: 700;
    margin: 0 0 10px;
    color: #f1f5f9;
  }}
  p {{
    color: #94a3b8;
    font-size: 15px;
    line-height: 1.65;
    margin: 0 0 28px;
    word-break: break-word;
  }}
  .actions {{
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 10px;
  }}
  .btn {{
    display: inline-flex;
    align-items: center;
    justify-content: center;
    padding: 10px 20px;
    border-radius: 10px;
    font-size: 14px;
    font-weight: 600;
    text-decoration: none;
    transition: transform 0.15s ease, background 0.15s ease, border-color 0.15s ease;
    cursor: pointer;
  }}
  .btn:hover {{
    transform: translateY(-1px);
  }}
  .btn-primary {{
    background: linear-gradient(135deg, #3b82f6, #6366f1);
    color: #fff;
    box-shadow: 0 8px 20px rgba(59, 130, 246, 0.28);
  }}
  .btn-primary:hover {{
    background: linear-gradient(135deg, #2563eb, #4f46e5);
  }}
  .btn-accent {{
    background: rgba(245, 158, 11, 0.18);
    color: #fbbf24;
    border: 1px solid rgba(245, 158, 11, 0.35);
  }}
  .btn-accent:hover {{
    background: rgba(245, 158, 11, 0.28);
  }}
  .btn-secondary {{
    background: rgba(51, 65, 85, 0.6);
    color: #e2e8f0;
    border: 1px solid rgba(148, 163, 184, 0.2);
  }}
  .btn-secondary:hover {{
    background: rgba(71, 85, 105, 0.8);
  }}
</style>
</head>
<body>
  <main class="card">
    <div class="badge">{badge_text}</div>
    <div class="code">{code}</div>
    <h1>{title}</h1>
    <p>{msg}</p>
    <div class="actions">
      {login_btn}
      <a href="javascript:history.back()" class="btn btn-primary">Go Back</a>
      <a href="/" class="btn btn-secondary">Home</a>
    </div>
  </main>
</body>
</html>"#,
        code = code,
        title = escaped_title,
        msg = escaped_msg,
        accent = accent,
        accent_soft = accent_soft,
        badge_text = badge_text,
        login_btn = login_btn,
    );

    let mut res = (status, Html(html)).into_response();
    res.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    res
}

impl From<sqlx::Error> for AppError {
    fn from(err: sqlx::Error) -> Self {
        AppError::Internal(format!("Database error: {}", err))
    }
}

impl From<minijinja::Error> for AppError {
    fn from(err: minijinja::Error) -> Self {
        AppError::Internal(format!("Template render error: {}", err))
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        AppError::Internal(format!("IO error: {}", err))
    }
}
