//! The HTTP side: the web UI at `/` and a small JSON API under `/api`.
//! Every request passes the guard first: Host and Origin validation, then
//! the access key for the API.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::{Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use mrmanatee_core::{Error, ServerConfig};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::app::App;
use crate::security::{self, Refusal};
use crate::ui;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
    img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'self'; \
    form-action 'self'";

#[derive(Clone)]
struct Shared {
    app: Arc<App>,
    server: Arc<ServerConfig>,
}

fn error_body(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn refuse(r: Refusal) -> Response {
    let status = StatusCode::from_u16(r.status()).unwrap_or(StatusCode::FORBIDDEN);
    let mut resp = error_body(status, r.message());
    if r == Refusal::NoKey {
        resp.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer realm=\"mrmanatee\""),
        );
    }
    resp
}

fn h(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

async fn guard(State(sh): State<Shared>, req: Request, next: Next) -> Response {
    let headers = req.headers();
    let host = h(headers, header::HOST);
    let is_api = req.uri().path().starts_with("/api/");
    let verdict = security::check_host(host, &sh.server)
        .and_then(|_| {
            security::check_origin(
                h(headers, header::ORIGIN),
                headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()),
                host,
                &sh.server,
            )
        })
        .and_then(|_| {
            if !is_api {
                return Ok(());
            }
            security::check_key(
                sh.server.access_key.as_deref(),
                h(headers, header::AUTHORIZATION),
                headers.get("x-api-key").and_then(|v| v.to_str().ok()),
            )
        })
        .and_then(|_| {
            let writes = !matches!(*req.method(), Method::GET | Method::HEAD);
            let json = h(headers, header::CONTENT_TYPE).is_some_and(|c| {
                c.trim()
                    .to_ascii_lowercase()
                    .starts_with("application/json")
            });
            if is_api && writes && !json {
                Err(Refusal::NotJson)
            } else {
                Ok(())
            }
        });
    if let Err(r) = verdict {
        return refuse(r);
    }
    let mut resp = next.run(req).await;
    let hd = resp.headers_mut();
    hd.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    hd.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    hd.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    hd.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if is_api {
        hd.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

async fn asset(req: Request) -> Response {
    match ui::find(req.uri().path()) {
        Some(a) => (
            [
                (header::CONTENT_TYPE, a.content_type),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            Body::from(a.body),
        )
            .into_response(),
        None => error_body(StatusCode::NOT_FOUND, "not found"),
    }
}

fn body_json(bytes: &Bytes) -> Result<Value, Response> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(json!({}));
    }
    serde_json::from_slice(bytes)
        .map_err(|e| error_body(StatusCode::BAD_REQUEST, &format!("bad JSON: {e}")))
}

fn failure(e: &Error) -> Response {
    let status = match e {
        Error::Config(_) | Error::BadWakePhrase(..) => StatusCode::BAD_REQUEST,
        _ => StatusCode::BAD_GATEWAY,
    };
    error_body(status, &e.user_message())
}

async fn snapshot(State(sh): State<Shared>) -> Response {
    Json(sh.app.snapshot()).into_response()
}

async fn settings(State(sh): State<Shared>, body: Bytes) -> Response {
    let patch = match body_json(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    match sh.app.save_settings(&patch) {
        Ok(s) => Json(s).into_response(),
        Err(e) => failure(&e),
    }
}

async fn command(State(sh): State<Shared>, body: Bytes) -> Response {
    let v = match body_json(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let text = v["text"].as_str().unwrap_or("").trim().to_string();
    if text.is_empty() {
        return error_body(StatusCode::BAD_REQUEST, "type a command first");
    }
    match sh.app.handle_text(&text).await {
        Ok(out) => Json(out).into_response(),
        Err(e) => failure(&e),
    }
}

async fn listening(State(sh): State<Shared>, body: Bytes) -> Response {
    let v = match body_json(&body) {
        Ok(v) => v,
        Err(r) => return r,
    };
    let on = v["on"].as_bool().unwrap_or(false);
    let app = sh.app.clone();
    let res = tokio::task::spawn_blocking(move || app.set_listening(on)).await;
    match res {
        Ok(Ok(())) => Json(sh.app.snapshot()).into_response(),
        Ok(Err(e)) => failure(&e),
        Err(e) => error_body(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn ptt_start(State(sh): State<Shared>) -> Response {
    let app = sh.app.clone();
    match tokio::task::spawn_blocking(move || app.ptt_start()).await {
        Ok(Ok(())) => Json(json!({"listening": true})).into_response(),
        Ok(Err(e)) => failure(&e),
        Err(e) => error_body(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn ptt_stop(State(sh): State<Shared>) -> Response {
    sh.app.ptt_stop();
    Json(json!({"listening": false})).into_response()
}

async fn check(State(sh): State<Shared>) -> Response {
    match sh.app.check_llmman().await {
        Ok(models) => Json(json!({"models": models})).into_response(),
        Err(e) => failure(&e),
    }
}

async fn dismiss(State(sh): State<Shared>) -> Response {
    sh.app.dismiss_error();
    Json(json!({})).into_response()
}

#[derive(Deserialize)]
struct EventsQuery {
    #[serde(default)]
    after: u64,
    /// Seconds to wait for news; at most 30.
    #[serde(default)]
    wait: u64,
}

async fn events(State(sh): State<Shared>, Query(q): Query<EventsQuery>) -> Response {
    let wait = Duration::from_secs(q.wait.min(30));
    let (events, last) = sh.app.events_after(q.after, wait).await;
    Json(json!({"events": events, "last": last})).into_response()
}

pub fn router(app: Arc<App>, server: ServerConfig) -> Router {
    let sh = Shared {
        app,
        server: Arc::new(server),
    };
    Router::new()
        .route("/api/snapshot", get(snapshot))
        .route("/api/settings", put(settings))
        .route("/api/command", post(command))
        .route("/api/listening", post(listening))
        .route("/api/ptt/start", post(ptt_start))
        .route("/api/ptt/stop", post(ptt_stop))
        .route("/api/llmman/check", post(check))
        .route("/api/dismiss", post(dismiss))
        .route("/api/events", get(events))
        .fallback(asset)
        .layer(middleware::from_fn_with_state(sh.clone(), guard))
        .with_state(sh)
}

pub struct RunningServer {
    pub addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl RunningServer {
    pub async fn stop(mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        let _ = self.task.await;
    }

    /// Resolves when the server ends by itself.
    pub async fn wait(&mut self) {
        let _ = (&mut self.task).await;
    }
}

/// Binds the configured address and starts serving. Refuses an address that
/// is not loopback unless an access key is set.
pub async fn start(app: Arc<App>, server: ServerConfig) -> Result<RunningServer, Error> {
    security::check_bind(&server.bind, server.access_key.as_deref()).map_err(Error::Config)?;
    let host = server
        .bind
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let ip: IpAddr = if host.eq_ignore_ascii_case("localhost") {
        IpAddr::from([127, 0, 0, 1])
    } else {
        host.parse()
            .map_err(|_| Error::Config(format!("{host:?} is not an IP address")))?
    };
    let listener = TcpListener::bind(SocketAddr::new(ip, server.port))
        .await
        .map_err(|e| Error::Config(format!("cannot listen on {ip}:{}: {e}", server.port)))?;
    let addr = listener
        .local_addr()
        .map_err(|e| Error::Config(e.to_string()))?;
    let router = router(app, server);
    let (tx, rx) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(RunningServer {
        addr,
        shutdown: Some(tx),
        task,
    })
}
