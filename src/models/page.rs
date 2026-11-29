use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct CustomPage {
    pub slug: String,
    pub title: String,
    pub content_html: String,
    pub is_published: i64,
    pub created_at: String,
    pub updated_at: String,
}
