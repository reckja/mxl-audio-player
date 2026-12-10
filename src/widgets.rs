//! Widgets for the operator screens of the platform (SPECIFICATION.md, V13): `GET /widgets` lists
//! them, `GET /widget/<id>` renders one component without the frame of the app. The page is the
//! same for all widgets (`web/widget.html`); the server checks the parameters and hands the
//! choice to the page.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};

use crate::server::AppState;

/// Version of every widget (the ids and parameters are a contract from 1.0.0 on).
const VERSION: &str = "1.0.0";

fn definitions() -> Vec<Value> {
    let player = json!({"type": "string", "description": "Player id"});
    let player_req =
        json!({"type": "object", "properties": {"player": player}, "required": ["player"]});
    vec![
        json!({"id": "transport", "title": "Transport", "params": player_req,
            "min_size": {"w": 360, "h": 200}, "version": VERSION}),
        json!({"id": "cartwall", "title": "Cartwall",
            "params": {"type": "object", "properties": {
                "bank": {"type": "integer", "minimum": 1, "description": "Bank, counted from 1"},
                "player": {"type": "string", "description": "Cartwall player id (default: the first cartwall)"}},
                "required": ["bank"]},
            "min_size": {"w": 480, "h": 320}, "version": VERSION}),
        json!({"id": "meters", "title": "Meter",
            "params": {"type": "object", "properties": {
                "player": {"type": "string", "description": "The outputs this player plays on"},
                "outputs": {"type": "string", "description": "Output keys, comma separated"}}},
            "min_size": {"w": 240, "h": 220}, "version": VERSION}),
        json!({"id": "playlist", "title": "Playlist", "params": player_req,
            "min_size": {"w": 320, "h": 240}, "version": VERSION}),
        json!({"id": "timecode", "title": "Timecode", "params": player_req,
            "min_size": {"w": 320, "h": 120}, "version": VERSION}),
    ]
}

/// Origins from `WIDGET_FRAME_ANCESTORS` that CORS may name (the keyword `'self'` is no origin).
fn cors_origins(app: &AppState) -> Vec<&str> {
    app.widget_frame_ancestors
        .split_whitespace()
        .filter(|o| o.starts_with("http://") || o.starts_with("https://"))
        .collect()
}

pub async fn list(
    State(app): State<Arc<AppState>>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    if method != Method::GET {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET")]).into_response();
    }
    let mut res = axum::Json(definitions()).into_response();
    let h = res.headers_mut();
    h.insert(header::VARY, HeaderValue::from_static("Origin"));
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|o| o.to_str().ok()) {
        if cors_origins(&app).contains(&origin) {
            if let Ok(v) = HeaderValue::from_str(origin) {
                h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
            }
        }
    }
    res
}

/// `OPTIONS` and every other method on `/widgets`: 405 with `Allow: GET`.
pub async fn not_allowed() -> Response {
    (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET")]).into_response()
}

fn bad(msg: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        axum::Json(json!({ "error": msg.into() })),
    )
        .into_response()
}

fn valid_player(s: &str) -> bool {
    crate::session::valid_id(s)
}

/// Check the query of a widget; the cleaned parameters on success.
fn check(id: &str, q: &std::collections::HashMap<String, String>) -> Result<Value, String> {
    let mut p = serde_json::Map::new();
    let player = q.get("player");
    if let Some(pl) = player {
        if !valid_player(pl) {
            return Err("player: a-z 0-9 -, 1 to 32 characters".into());
        }
        p.insert("player".into(), json!(pl));
    }
    match id {
        "transport" | "playlist" | "timecode" => {
            if player.is_none() {
                return Err("player is required".into());
            }
        }
        "cartwall" => {
            let bank: u32 = q
                .get("bank")
                .ok_or("bank is required")?
                .parse()
                .map_err(|_| "bank: a whole number from 1")?;
            if bank == 0 {
                return Err("bank: counted from 1".into());
            }
            p.insert("bank".into(), json!(bank));
        }
        "meters" => {
            if let Some(o) = q.get("outputs") {
                let keys: Vec<&str> = o.split(',').collect();
                if keys.is_empty()
                    || keys.len() > 64
                    || keys.iter().any(|k| !crate::outputs::valid_key(k))
                {
                    return Err("outputs: output keys separated by commas".into());
                }
                p.insert("outputs".into(), json!(keys));
            }
        }
        _ => {}
    }
    Ok(Value::Object(p))
}

pub async fn page(
    State(app): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(q): Query<std::collections::HashMap<String, String>>,
) -> Response {
    if !definitions().iter().any(|d| d["id"] == id) {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error": format!("widget {id}")})),
        )
            .into_response();
    }
    let theme = q.get("theme").map_or("auto", String::as_str);
    if !["auto", "dark", "light", "transparent"].contains(&theme) {
        return bad("theme: auto, dark, light or transparent");
    }
    let lang = q.get("lang").map_or("en", String::as_str);
    if !["en", "de"].contains(&lang) {
        return bad("lang: en or de");
    }
    let params = match check(&id, &q) {
        Ok(p) => p,
        Err(e) => return bad(e),
    };
    let config = json!({ "id": id, "params": params, "theme": theme, "lang": lang });
    // `<` is escaped so that no value can close the script element
    let config = config.to_string().replace('<', "\\u003c");
    let html = include_str!("../web/widget.html").replace("/*WIDGET_CONFIG*/null", &config);
    let csp = format!("frame-ancestors {}", app.widget_frame_ancestors);
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
            (header::CONTENT_SECURITY_POLICY, csp.as_str()),
        ],
        html,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn state(ancestors: &str) -> Arc<AppState> {
        let (mut app, dir) = crate::api::tests::app(None);
        std::mem::forget(dir);
        Arc::get_mut(&mut app).unwrap().widget_frame_ancestors = ancestors.into();
        app
    }

    async fn req(
        app: &Arc<AppState>,
        method: &str,
        uri: &str,
        origin: Option<&str>,
    ) -> (StatusCode, HeaderMap, String) {
        let mut r = Request::builder().method(method).uri(uri);
        if let Some(o) = origin {
            r = r.header("origin", o);
        }
        let res = crate::server::router(app.clone())
            .oneshot(r.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (st, h) = (res.status(), res.headers().clone());
        let b = res.into_body().collect().await.unwrap().to_bytes();
        (st, h, String::from_utf8_lossy(&b).into_owned())
    }

    #[test]
    fn parameters_are_checked() {
        let q = |v: &[(&str, &str)]| {
            v.iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        assert!(check("transport", &q(&[])).is_err());
        assert!(check("transport", &q(&[("player", "cl")])).is_ok());
        assert!(check("transport", &q(&[("player", "Bad Id")])).is_err());
        assert!(check("cartwall", &q(&[])).is_err());
        assert!(check("cartwall", &q(&[("bank", "0")])).is_err());
        assert!(check("cartwall", &q(&[("bank", "x")])).is_err());
        assert_eq!(check("cartwall", &q(&[("bank", "2")])).unwrap()["bank"], 2);
        assert!(check("meters", &q(&[])).is_ok());
        assert!(check("meters", &q(&[("outputs", "main,surr")])).is_ok());
        assert!(check("meters", &q(&[("outputs", "Main!")])).is_err());
    }

    #[tokio::test]
    async fn list_cors_and_methods() {
        let app = state("'self' https://panel.example.com");
        let (st, h, body) = req(&app, "GET", "/widgets", Some("https://panel.example.com")).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            h["access-control-allow-origin"],
            "https://panel.example.com"
        );
        assert_eq!(h["vary"], "Origin");
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 5);
        let (_, h, _) = req(&app, "GET", "/widgets", Some("https://evil.example.com")).await;
        assert!(h.get("access-control-allow-origin").is_none());
        let (_, h, _) = req(&app, "GET", "/widgets", None).await;
        assert!(h.get("access-control-allow-origin").is_none());
        for m in ["POST", "PUT", "DELETE", "OPTIONS"] {
            let (st, h, _) = req(&app, m, "/widgets", None).await;
            assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{m}");
            assert_eq!(h["allow"], "GET");
        }
    }

    #[tokio::test]
    async fn widget_pages() {
        let app = state("'self' https://panel.example.com");
        let (st, h, body) = req(&app, "GET", "/widget/transport?player=cl&theme=light", None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            h["content-security-policy"],
            "frame-ancestors 'self' https://panel.example.com"
        );
        assert!(h.get("x-frame-options").is_none());
        assert!(body.contains(r#""id":"transport""#) && body.contains(r#""theme":"light""#));
        assert!(!body.contains("/*WIDGET_CONFIG*/null"));
        // default theme follows the browser; every listed value is accepted
        let (_, _, body) = req(&app, "GET", "/widget/transport?player=cl", None).await;
        assert!(body.contains(r#""theme":"auto""#));
        for th in ["auto", "dark", "light", "transparent"] {
            let url = format!("/widget/transport?player=cl&theme={th}");
            assert_eq!(req(&app, "GET", &url, None).await.0, StatusCode::OK);
        }
        assert_eq!(
            req(&app, "GET", "/widget/nope", None).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            req(&app, "GET", "/widget/transport", None).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            req(&app, "GET", "/widget/cartwall?bank=0", None).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            req(&app, "GET", "/widget/cartwall?bank=1", None).await.0,
            StatusCode::OK
        );
        assert_eq!(
            req(&app, "GET", "/widget/timecode?player=cl&theme=red", None)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            req(&app, "GET", "/widget/meters", None).await.0,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn widget_language() {
        let app = state("'self'");
        let (st, _, body) = req(&app, "GET", "/widget/meters", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(body.contains(r#""lang":"en""#));
        let (st, _, body) = req(&app, "GET", "/widget/meters?lang=de", None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(body.contains(r#""lang":"de""#));
        assert_eq!(
            req(&app, "GET", "/widget/meters?lang=fr", None).await.0,
            StatusCode::BAD_REQUEST
        );
    }
}
