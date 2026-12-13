use crate::error::AppError;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};
use std::path::Path;

pub const DEFAULT_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/1clickmake/crust_plugin/main/registry.json";
pub const BUILTIN_MESSENGER_ALERTS_ID: &str = "messenger_alerts";

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct InstalledPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    pub plugin_type: String,
    pub enabled: i64,
    pub manifest_json: String,
    pub config_json: String,
    pub install_path: String,
    pub port: i64,
    pub installed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryPlugin {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_light")]
    pub plugin_type: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub files: Vec<String>,
}

fn default_light() -> String {
    "light".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginRegistry {
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub plugins: Vec<RegistryPlugin>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginSlotDef {
    pub name: String,
    pub template: String,
    #[serde(default)]
    pub boards: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginSettingField {
    pub key: String,
    pub label: String,
    #[serde(default = "default_text_type", rename = "type")]
    pub field_type: String,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub label_i18n: std::collections::HashMap<String, String>,
    #[serde(default)]
    pub help_i18n: std::collections::HashMap<String, String>,
}

fn default_text_type() -> String {
    "text".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginManifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default = "default_light")]
    pub plugin_type: String,
    #[serde(default)]
    pub uses_payment: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tables: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub slots: Vec<PluginSlotDef>,
    #[serde(default)]
    pub admin_settings: Vec<PluginSettingField>,
    #[serde(default)]
    pub sha256: std::collections::HashMap<String, String>,
}

pub async fn list_installed(pool: &SqlitePool) -> Vec<InstalledPlugin> {
    sqlx::query_as::<_, InstalledPlugin>(
        "SELECT id, name, version, plugin_type, enabled, manifest_json, config_json, install_path, port, installed_at
         FROM installed_plugins ORDER BY installed_at DESC",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

fn validate_allowed_registry_url(raw: &str) -> Result<String, AppError> {
    let u = raw.trim().trim_end_matches('/');
    const ALLOWED_PREFIXES: &[&str] = &[
        "https://raw.githubusercontent.com/1clickmake/crust_plugin",
        "https://github.com/1clickmake/crust_plugin",
    ];
    if !ALLOWED_PREFIXES.iter().any(|p| u == *p || u.starts_with(&format!("{}/", p))) {
        return Err(AppError::BadRequest(
            "Only official HTTPS plugin registry URLs (1clickmake/crust_plugin) are allowed.".into(),
        ));
    }
    Ok(u.to_string())
}

pub async fn fetch_registry(registry_url: Option<&str>) -> Result<PluginRegistry, AppError> {
    let url = match registry_url.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(u) => validate_allowed_registry_url(u)?,
        None => DEFAULT_REGISTRY_URL.to_string(),
    };

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let resp = client
        .get(&url)
        .header("User-Agent", "CRust-Plugin-Manager/2.0")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("Failed to fetch plugin marketplace: {}", e)))?;

    if !resp.status().is_success() {
        return Err(AppError::BadRequest(format!(
            "Marketplace response error (HTTP {})",
            resp.status()
        )));
    }
    resp.json::<PluginRegistry>()
        .await
        .map_err(|e| AppError::Internal(format!("Failed to parse registry.json: {}", e)))
}

pub async fn install_from_registry(
    pool: &SqlitePool,
    plugin_id: &str,
    raw_base_url: Option<&str>,
) -> Result<InstalledPlugin, AppError> {
    let clean_id: String = plugin_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if clean_id.is_empty() {
        return Err(AppError::BadRequest(crate::i18n::tr_default("err.invalid_plugin_id", &[])));
    }

    let base = match raw_base_url.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(u) => validate_allowed_registry_url(u)?,
        None => "https://raw.githubusercontent.com/1clickmake/crust_plugin/main".to_string(),
    };

    let registry_url = format!("{}/registry.json", base);
    let reg = fetch_registry(Some(&registry_url)).await?;
    let entry = reg
        .plugins
        .into_iter()
        .find(|p| p.id == clean_id)
        .ok_or_else(|| AppError::NotFound(crate::i18n::tr_default("err.plugin_not_found", &[("id", &clean_id)])))?;

    let folder = if entry.folder.trim().is_empty() {
        clean_id.clone()
    } else {
        entry.folder.trim().to_string()
    };

    let install_dir = Path::new("plugins").join(&clean_id);
    std::fs::create_dir_all(&install_dir)
        .map_err(|e| AppError::Internal(format!("Failed to create plugin directory: {}", e)))?;

    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| AppError::Internal(e.to_string()))?;
    let manifest_url = format!("{}/{}/plugin.json", base, folder);
    let manifest_text = client
        .get(&manifest_url)
        .header("User-Agent", "CRust-Plugin-Manager/2.0")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| AppError::Internal(format!("Failed to download plugin.json: {}", e)))?
        .text()
        .await
        .map_err(|e| AppError::Internal(format!("Failed to read plugin.json: {}", e)))?;

    let manifest: PluginManifest = serde_json::from_str(&manifest_text)
        .map_err(|e| AppError::BadRequest(format!("Failed to parse plugin.json: {}", e)))?;

    std::fs::write(install_dir.join("plugin.json"), &manifest_text)
        .map_err(|e| AppError::Internal(format!("Failed to save plugin.json: {}", e)))?;

    // Download declared files (widgets, admin partials, migrations, etc.)
    let mut files_to_fetch = entry.files.clone();
    for f in &manifest.files {
        if !files_to_fetch.contains(f) {
            files_to_fetch.push(f.clone());
        }
    }
    for slot in &manifest.slots {
        if !files_to_fetch.contains(&slot.template) {
            files_to_fetch.push(slot.template.clone());
        }
    }
    for rel in files_to_fetch {
        let rel_clean = rel.trim_start_matches('/');
        if rel_clean.contains("..") {
            continue;
        }
        let file_url = format!("{}/{}/{}", base, folder, rel_clean);
        if let Ok(r) = client
            .get(&file_url)
            .header("User-Agent", "CRust-Plugin-Manager/2.0")
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .await
        {
            if r.status().is_success() {
                if let Ok(bytes) = r.bytes().await {
                    if let Some(expected_hex) = manifest.sha256.get(rel_clean) {
                        use sha2::{Digest, Sha256};
                        let actual_hex = hex::encode(Sha256::digest(&bytes));
                        if !actual_hex.eq_ignore_ascii_case(expected_hex.trim()) {
                            return Err(AppError::BadRequest(format!(
                                "Plugin file SHA-256 mismatch for {}",
                                rel_clean
                            )));
                        }
                    }
                    let target = install_dir.join(rel_clean);
                    if let Some(parent) = target.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(target, bytes);
                }
            }
        }
    }

    let install_sql_path = install_dir.join("migrations").join("install.sql");
    if install_sql_path.exists() {
        if let Ok(sql) = std::fs::read_to_string(&install_sql_path) {
            if !sql.trim().is_empty() {
                let _ = sqlx::raw_sql(&sql).execute(pool).await;
            }
        }
    }

    let now = Utc::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let install_path_str = install_dir.to_string_lossy().to_string();
    sqlx::query(
        "INSERT INTO installed_plugins (id, name, version, plugin_type, enabled, manifest_json, config_json, install_path, port, installed_at)
         VALUES (?, ?, ?, ?, 1, ?, '{}', ?, 0, ?)
         ON CONFLICT(id) DO UPDATE SET
           name = excluded.name,
           version = excluded.version,
           plugin_type = excluded.plugin_type,
           manifest_json = excluded.manifest_json,
           install_path = excluded.install_path",
    )
    .bind(&manifest.id)
    .bind(&manifest.name)
    .bind(&manifest.version)
    .bind(&manifest.plugin_type)
    .bind(&manifest_text)
    .bind(&install_path_str)
    .bind(&now)
    .execute(pool)
    .await?;

    Ok(InstalledPlugin {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        plugin_type: manifest.plugin_type,
        enabled: 1,
        manifest_json: manifest_text,
        config_json: "{}".to_string(),
        install_path: install_path_str,
        port: 0,
        installed_at: now,
    })
}

pub async fn get_plugin(pool: &SqlitePool, id: &str) -> Result<InstalledPlugin, AppError> {
    sqlx::query_as::<_, InstalledPlugin>(
        "SELECT id, name, version, plugin_type, enabled, manifest_json, config_json, install_path, port, installed_at
         FROM installed_plugins WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::NotFound(crate::i18n::tr_default("err.installed_plugin_not_found", &[])))
}

pub async fn save_plugin_config(pool: &SqlitePool, id: &str, config_json: &str) -> Result<(), AppError> {
    sqlx::query("UPDATE installed_plugins SET config_json = ? WHERE id = ?")
        .bind(config_json)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn list_enabled_sidebar_plugins(pool: &SqlitePool) -> Vec<InstalledPlugin> {
    sqlx::query_as::<_, InstalledPlugin>(
        "SELECT id, name, version, plugin_type, enabled, manifest_json, config_json, install_path, port, installed_at
         FROM installed_plugins WHERE enabled = 1 ORDER BY installed_at ASC",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_default()
}

pub async fn toggle_plugin(pool: &SqlitePool, id: &str) -> Result<(), AppError> {
    sqlx::query("UPDATE installed_plugins SET enabled = CASE WHEN enabled = 1 THEN 0 ELSE 1 END WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_plugin(pool: &SqlitePool, id: &str) -> Result<(), AppError> {
    if let Ok(p) = get_plugin(pool, id).await {
        if p.plugin_type == "builtin" {
            return Ok(());
        }
    }
    let clean_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if !clean_id.is_empty() {
        let dir = Path::new("plugins").join(&clean_id);
        let uninstall_sql_path = dir.join("migrations").join("uninstall.sql");
        if uninstall_sql_path.exists() {
            if let Ok(sql) = std::fs::read_to_string(&uninstall_sql_path) {
                if !sql.trim().is_empty() {
                    let _ = sqlx::raw_sql(&sql).execute(pool).await;
                }
            }
        }
        // Also drop any declared plugin_{id}_* tables safely
        if let Ok(p) = get_plugin(pool, &clean_id).await {
            if let Ok(manifest) = serde_json::from_str::<PluginManifest>(&p.manifest_json) {
                let expected_prefix = format!("plugin_{}_", clean_id);
                for tbl in manifest.tables {
                    if tbl.starts_with(&expected_prefix)
                        && tbl.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    {
                        let drop_q = format!("DROP TABLE IF EXISTS {}", tbl);
                        let _ = sqlx::raw_sql(&drop_q).execute(pool).await;
                    }
                }
            }
        }
        if dir.exists() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    sqlx::query("DELETE FROM installed_plugins WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn render_slot_html(pool: &SqlitePool, slot_name: &str, board_table: Option<&str>) -> String {
    let plugins = list_installed(pool).await;
    let mut out = String::new();
    for p in plugins {
        if p.enabled != 1 {
            continue;
        }
        let Ok(manifest) = serde_json::from_str::<PluginManifest>(&p.manifest_json) else {
            continue;
        };
        for slot in manifest.slots {
            if slot.name != slot_name {
                continue;
            }
            if !slot.boards.is_empty() {
                let bt = board_table.unwrap_or("");
                if !slot.boards.iter().any(|b| b == "*" || b == bt) {
                    continue;
                }
            }
            let tpl_path = Path::new(&p.install_path).join(slot.template.trim_start_matches('/'));
            if let Ok(content) = std::fs::read_to_string(tpl_path) {
                out.push_str(&content);
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_registry_allowlist_blocks_untrusted_urls() {
        assert!(validate_allowed_registry_url("https://raw.githubusercontent.com/1clickmake/crust_plugin/main").is_ok());
        assert!(validate_allowed_registry_url("https://github.com/1clickmake/crust_plugin/releases").is_ok());
        assert!(validate_allowed_registry_url("http://127.0.0.1:8080/evil").is_err());
        assert!(validate_allowed_registry_url("http://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_allowed_registry_url("https://evil.example.com/crust_plugin").is_err());
    }
}
