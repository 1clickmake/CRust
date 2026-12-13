use crate::error::AppError;
use crate::handlers::web::build_base_context;
use crate::middlewares::auth::{ensure_csrf_cookie, AuthContext};
use crate::services::payment_service::{self, PaymentConfig};
use crate::services::plugin_service::{self, PluginManifest, DEFAULT_REGISTRY_URL};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap};
use axum::response::{Html, IntoResponse, Redirect};
use axum::Form;
use axum_extra::extract::CookieJar;
use minijinja::context;
use serde::Deserialize;
use std::collections::HashMap;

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

#[derive(Deserialize)]
pub struct PluginInstallForm {
    pub plugin_id: String,
    pub raw_base_url: Option<String>,
    pub csrf_token: Option<String>,
}

#[derive(Deserialize)]
pub struct PluginIdForm {
    pub plugin_id: String,
    pub csrf_token: Option<String>,
}

pub async fn admin_plugins_page(
    State(state): State<AppState>,
    auth: AuthContext,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    let _admin = auth.require_admin()?;
    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (_theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;

    let installed = plugin_service::list_installed(&state.db).await;
    let (market_plugins, market_error) = match plugin_service::fetch_registry(None).await {
        Ok(reg) => (reg.plugins, String::new()),
        Err(e) => (Vec::new(), e.to_string()),
    };

    let html = state.render_template(
        "admin/plugins.html",
        context! {
            installed => installed,
            market_plugins => market_plugins,
            market_error => market_error,
            default_registry_url => DEFAULT_REGISTRY_URL,
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn admin_plugins_install(
    State(state): State<AppState>,
    auth: AuthContext,
    Form(form): Form<PluginInstallForm>,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    auth.verify_csrf(form.csrf_token.as_deref())?;
    plugin_service::install_from_registry(&state.db, &form.plugin_id, form.raw_base_url.as_deref()).await?;
    Ok(Redirect::to("/admin/plugins?installed=1"))
}

pub async fn admin_plugins_toggle(
    State(state): State<AppState>,
    auth: AuthContext,
    Form(form): Form<PluginIdForm>,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    auth.verify_csrf(form.csrf_token.as_deref())?;
    plugin_service::toggle_plugin(&state.db, &form.plugin_id).await?;
    Ok(Redirect::to("/admin/plugins?updated=1"))
}

pub async fn admin_plugins_delete(
    State(state): State<AppState>,
    auth: AuthContext,
    Form(form): Form<PluginIdForm>,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    auth.verify_csrf(form.csrf_token.as_deref())?;
    plugin_service::delete_plugin(&state.db, &form.plugin_id).await?;
    Ok(Redirect::to("/admin/plugins?deleted=1"))
}

pub async fn admin_plugin_settings_page(
    State(state): State<AppState>,
    auth: AuthContext,
    headers: HeaderMap,
    Path(id): Path<String>,
    jar: CookieJar,
) -> Result<impl IntoResponse, AppError> {
    let _admin = auth.require_admin()?;
    let (jar, csrf) = ensure_csrf_cookie(&auth, jar);
    let (_theme, base) = build_base_context(&state, &auth, Some(csrf), None).await?;

    let plugin = plugin_service::get_plugin(&state.db, &id).await?;
    let pay_cfg = payment_service::load_config(&state.db).await;
    let origin = infer_origin(&headers, &state);
    let manifest: PluginManifest = serde_json::from_str(&plugin.manifest_json)
        .unwrap_or(PluginManifest {
            id: plugin.id.clone(),
            name: plugin.name.clone(),
            version: plugin.version.clone(),
            plugin_type: plugin.plugin_type.clone(),
            uses_payment: false,
            description: String::new(),
            tables: Vec::new(),
            files: Vec::new(),
            slots: Vec::new(),
            admin_settings: Vec::new(),
            sha256: HashMap::new(),
        });
    let saved_config: HashMap<String, String> =
        serde_json::from_str(&plugin.config_json).unwrap_or_default();

    let current_lang = base
        .get_attr("current_lang")
        .ok()
        .and_then(|v| v.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| "en".to_string());

    let render_partial = |rel: &str| -> String {
        let p = std::path::Path::new(&plugin.install_path).join(rel);
        let Ok(src) = std::fs::read_to_string(&p) else {
            return String::new();
        };
        let mut env = minijinja::Environment::new();
        if env.add_template("partial", &src).is_err() {
            return String::new();
        }
        let Ok(tmpl) = env.get_template("partial") else {
            return String::new();
        };
        tmpl.render(context! {
            plugin => &plugin,
            manifest => &manifest,
            saved_config => &saved_config,
            pay_cfg => &pay_cfg,
            site_origin => &origin,
            current_lang => &current_lang,
        })
        .unwrap_or_default()
    };

    let plugin_custom_html = render_partial("admin/settings.html");
    let plugin_embed_html = render_partial("admin/widget_embed.html");

    let html = state.render_template(
        "admin/plugin_settings.html",
        context! {
            plugin => plugin,
            manifest => manifest,
            saved_config => saved_config,
            pay_cfg => pay_cfg,
            site_origin => origin,
            plugin_custom_html => plugin_custom_html,
            plugin_embed_html => plugin_embed_html,
            ..base
        },
    )?;
    Ok((jar, Html(html)))
}

pub async fn admin_plugin_settings_save(
    State(state): State<AppState>,
    auth: AuthContext,
    Path(id): Path<String>,
    Form(mut form): Form<HashMap<String, String>>,
) -> Result<Redirect, AppError> {
    let _admin = auth.require_admin()?;
    let csrf = form.remove("csrf_token");
    auth.verify_csrf(csrf.as_deref())?;

    let plugin = plugin_service::get_plugin(&state.db, &id).await?;
    let manifest = serde_json::from_str::<PluginManifest>(&plugin.manifest_json).ok();
    let uses_payment = manifest.as_ref().map(|m| m.uses_payment).unwrap_or(false);

    if let Some(m) = &manifest {
        for f in &m.admin_settings {
            if f.field_type == "checkbox" && !form.contains_key(&f.key) {
                form.insert(f.key.clone(), "0".to_string());
            }
        }
    }

    if uses_payment {
        let pay_cfg = PaymentConfig {
            polar_enabled: form.remove("polar_enabled").is_some(),
            polar_server: form
                .remove("polar_server")
                .map(|v| if v.eq_ignore_ascii_case("production") { "production".into() } else { "sandbox".into() })
                .unwrap_or_else(|| "sandbox".into()),
            polar_access_token: form.remove("polar_access_token").unwrap_or_default().trim().to_string(),
            polar_webhook_secret: form.remove("polar_webhook_secret").unwrap_or_default().trim().to_string(),
            coffee_product_id: form.remove("coffee_product_id").unwrap_or_default().trim().to_string(),
            coffee_usd: form
                .remove("coffee_usd")
                .and_then(|v| v.trim().parse::<i64>().ok())
                .unwrap_or(1)
                .clamp(1, 10000),
            paypal_enabled: form.remove("paypal_enabled").is_some(),
            paypal_mode: form
                .remove("paypal_mode")
                .map(|v| if v.eq_ignore_ascii_case("live") { "live".into() } else { "sandbox".into() })
                .unwrap_or_else(|| "sandbox".into()),
            paypal_client_id: form.remove("paypal_client_id").unwrap_or_default().trim().to_string(),
            paypal_client_secret: form.remove("paypal_client_secret").unwrap_or_default().trim().to_string(),
            paypal_webhook_id: form.remove("paypal_webhook_id").unwrap_or_default().trim().to_string(),
        };
        payment_service::save_config(&state.db, &pay_cfg).await?;
    }

    let json_str = serde_json::to_string(&form)
        .map_err(|e| AppError::Internal(format!("Failed to save settings: {}", e)))?;
    plugin_service::save_plugin_config(&state.db, &id, &json_str).await?;
    Ok(Redirect::to(&format!("/admin/plugins/{}/settings?saved=1", id)))
}

pub async fn api_plugin_widget_js(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let Ok(plugin) = plugin_service::get_plugin(&state.db, &id).await else {
        return ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], String::new());
    };
    if plugin.enabled != 1 {
        return ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], String::new());
    }

    let pay_cfg = payment_service::load_config(&state.db).await;
    let saved_config: HashMap<String, String> =
        serde_json::from_str(&plugin.config_json).unwrap_or_default();

    let headline = saved_config
        .get("headline")
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| "☕ Buy us a coffee & Support Open Source".to_string());
    let subtext = saved_config
        .get("subtext")
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| "Your coffee sponsorship directly fuels new open-source releases.".to_string());
    let btn_label = saved_config
        .get("button_label")
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| "☕ Support with Coffee".to_string());

    let tiers: Vec<serde_json::Value> = saved_config
        .get("sponsor_tiers_json")
        .and_then(|raw| serde_json::from_str::<Vec<serde_json::Value>>(raw).ok())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec![serde_json::json!({ "label": "☕ Buy a Coffee", "usd": pay_cfg.coffee_usd })]);

    let cfg_json = serde_json::json!({
        "headline": headline,
        "subtext": subtext,
        "button_label": btn_label,
        "coffee_usd": pay_cfg.coffee_usd,
        "tiers": tiers,
        "polar_enabled": pay_cfg.polar_enabled && !pay_cfg.polar_access_token.is_empty() && !pay_cfg.coffee_product_id.is_empty(),
        "paypal_enabled": pay_cfg.paypal_enabled && !pay_cfg.paypal_client_id.is_empty() && !pay_cfg.paypal_client_secret.is_empty()
    });

    let js = format!(
        r#"(function(){{
  var C = {cfg_json};
  var selectedUsd = (C.tiers && C.tiers[0] && C.tiers[0].usd) ? C.tiers[0].usd : (C.coffee_usd || 1);
  if (!document.querySelector('script[src*="@polar-sh/checkout"]')) {{
    var ps = document.createElement('script');
    ps.defer = true;
    ps.src = 'https://cdn.jsdelivr.net/npm/@polar-sh/checkout@latest/dist/embed.global.js';
    document.head.appendChild(ps);
  }}
  var host = document.getElementById('crust-sponsor-widget');
  if (host) {{
    host.innerHTML = '<div style="background:linear-gradient(135deg,rgba(245,158,11,0.12),rgba(99,102,241,0.1));border:1px solid rgba(245,158,11,0.35);border-radius:14px;padding:16px 20px;margin:12px 0;display:flex;justify-content:space-between;align-items:center;flex-wrap:wrap;gap:14px;">'
      + '<div style="flex:1;min-width:220px;"><div style="font-size:15px;font-weight:800;margin-bottom:4px;">' + esc(C.headline) + '</div>'
      + '<div style="font-size:13px;opacity:0.85;">' + esc(C.subtext) + '</div></div>'
      + '<button type="button" onclick="openCRustSponsorModal()" style="padding:10px 18px;border-radius:10px;border:none;background:linear-gradient(135deg,#f59e0b,#ea580c);color:#fff;font-weight:800;font-size:13.5px;cursor:pointer;">' + esc(C.button_label) + '</button></div>';
  }}
  function esc(s){{ var d=document.createElement('div'); d.textContent=s||''; return d.innerHTML; }}
  function renderTiers(){{
    var wrap = document.getElementById('crustSponsorTiers');
    if (!wrap || !C.tiers) return;
    wrap.innerHTML = C.tiers.map(function(t){{
      var active = Number(t.usd) === Number(selectedUsd);
      return '<button type="button" onclick="selectCRustSponsorUsd(' + Number(t.usd) + ')" style="display:flex;justify-content:space-between;align-items:center;width:100%;padding:10px 12px;border-radius:10px;cursor:pointer;border:1.5px solid ' + (active ? '#fbbf24' : 'rgba(148,163,184,0.25)') + ';background:' + (active ? 'rgba(251,191,36,0.15)' : 'rgba(15,23,42,0.6)') + ';color:#f8fafc;font-weight:700;font-size:13.5px;">'
        + '<span>' + esc(t.label) + '</span><strong style="color:' + (active ? '#fbbf24' : '#cbd5e1') + ';">$' + Number(t.usd) + '</strong></button>';
    }}).join('');
    var pb = document.getElementById('crustSponsorPolarBtn');
    if (pb) pb.textContent = '💳 Card Checkout ($' + selectedUsd + ' · Polar)';
    var ppb = document.getElementById('crustSponsorPaypalBtn');
    if (ppb) ppb.textContent = '🅿️ Pay with PayPal ($' + selectedUsd + ')';
  }}
  window.selectCRustSponsorUsd = function(u){{ selectedUsd = Number(u) || 1; renderTiers(); }};
  function ensureModal(){{
    if (document.getElementById('crustSponsorModal')) return;
    var wrap = document.createElement('div');
    wrap.id = 'crustSponsorModal';
    wrap.style.cssText = 'display:none;position:fixed;inset:0;z-index:99999;background:rgba(2,6,23,0.72);backdrop-filter:blur(6px);align-items:center;justify-content:center;padding:16px;';
    wrap.onclick = function(e){{ if(e.target===wrap) wrap.style.display='none'; }};
    var html = '<div style="width:100%;max-width:420px;background:#0f172a;color:#f8fafc;border:1px solid rgba(245,158,11,0.4);border-radius:20px;padding:26px 24px;position:relative;">'
      + '<button type="button" onclick="document.getElementById(\'crustSponsorModal\').style.display=\'none\'" style="position:absolute;top:16px;right:16px;width:32px;height:32px;border-radius:50%;border:1px solid rgba(148,163,184,0.25);background:rgba(255,255,255,0.05);color:#cbd5e1;cursor:pointer;">✕</button>'
      + '<h3 style="margin:0 0 8px;">' + esc(C.headline) + '</h3>'
      + '<p style="margin:0 0 14px;font-size:13.5px;color:#cbd5e1;">' + esc(C.subtext) + '</p>'
      + '<div id="crustSponsorTiers" style="display:flex;flex-direction:column;gap:8px;margin-bottom:14px;"></div>';
    if (C.polar_enabled) {{
      html += '<button type="button" id="crustSponsorPolarBtn" onclick="crustSponsorPay(\'polar\',this)" style="width:100%;padding:12px;border-radius:10px;border:none;background:linear-gradient(135deg,#6366f1,#3b82f6);color:#fff;font-weight:800;cursor:pointer;margin-bottom:10px;">💳 Card Checkout ($' + selectedUsd + ' · Polar)</button>';
    }}
    if (C.paypal_enabled) {{
      html += '<button type="button" id="crustSponsorPaypalBtn" onclick="crustSponsorPay(\'paypal\',this)" style="width:100%;padding:12px;border-radius:10px;border:none;background:#0070ba;color:#fff;font-weight:800;cursor:pointer;margin-bottom:10px;">🅿️ Pay with PayPal ($' + selectedUsd + ')</button>';
    }}
    html += '</div>';
    wrap.innerHTML = html;
    document.body.appendChild(wrap);
  }}
  window.openCRustSponsorModal = function(){{
    ensureModal();
    renderTiers();
    var m = document.getElementById('crustSponsorModal');
    if (m) m.style.display = 'flex';
  }};
  window.crustSponsorPay = function(provider, btn){{
    var orig = btn.textContent;
    btn.disabled = true;
    btn.textContent = '⏳ Preparing checkout...';
    var ep = provider === 'paypal' ? '/api/payment/paypal/checkout' : '/api/payment/polar/checkout';
    fetch(ep, {{ method:'POST', headers:{{'Content-Type':'application/json'}}, body:JSON.stringify({{product_key:'coffee', amount_usd: selectedUsd}}) }})
      .then(function(r){{ return r.json().then(function(d){{ return {{ok:r.ok, d:d}}; }}); }})
      .then(function(res){{
        if (!res.ok || !res.d.success) {{ alert((res.d && res.d.error) || 'Checkout failed'); return; }}
        var url = res.d.checkout_url || res.d.approve_url;
        if (provider === 'polar') {{
          var embedApi = (window.Polar && window.Polar.EmbedCheckout) || window.PolarEmbedCheckout;
          if (embedApi && typeof embedApi.create === 'function') {{
            document.getElementById('crustSponsorModal').style.display = 'none';
            embedApi.create(url, {{ theme: 'dark' }});
            return;
          }}
        }}
        window.open(url, '_blank');
      }})
      .finally(function(){{ btn.disabled = false; btn.textContent = orig; }});
  }};
}})();"#,
        cfg_json = cfg_json
    );
    ([(header::CONTENT_TYPE, "application/javascript; charset=utf-8")], js)
}
