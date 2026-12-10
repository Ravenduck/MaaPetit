//! Browser credentials live only in the desktop process. Restart invalidates all sessions.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::IntoResponse,
};
use tokio::sync::watch;

const SESSION_TTL: Duration = Duration::from_secs(8 * 3600);
const COOKIE: &str = "maapetit_panel";

struct Code {
    value: String,
    expires: Instant,
    attempts: u8,
}

#[derive(Default)]
struct Credentials {
    code: Option<Code>,
    sessions: HashMap<String, Instant>,
}

static CREDENTIALS: OnceLock<Mutex<Credentials>> = OnceLock::new();
static REVOCATION: OnceLock<watch::Sender<u64>> = OnceLock::new();

fn credentials() -> &'static Mutex<Credentials> {
    CREDENTIALS.get_or_init(Default::default)
}

fn revocation() -> &'static watch::Sender<u64> {
    REVOCATION.get_or_init(|| watch::channel(0).0)
}

fn secret<const N: usize>() -> Result<String, String> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(|e| e.to_string())?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn issue_code() -> Result<String, String> {
    let value = secret::<5>()?;
    credentials().lock().map_err(|e| e.to_string())?.code = Some(Code {
        value: value.clone(),
        expires: Instant::now() + Duration::from_secs(120),
        attempts: 5,
    });
    Ok(value)
}

pub fn revoke_web_sessions() {
    let mut guard = credentials().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Credentials::default();
    revocation().send_modify(|generation| *generation = generation.wrapping_add(1));
}

impl Credentials {
    fn exchange(&mut self, code: &str, now: Instant) -> Option<String> {
        let mut issued = self.code.take()?;
        if issued.expires <= now || issued.attempts == 0 {
            return None;
        }
        if !issued.value.eq_ignore_ascii_case(code) {
            issued.attempts -= 1;
            self.code = Some(issued);
            return None;
        }
        self.sessions.retain(|_, end| *end > now);
        if self.sessions.len() >= 32 {
            return None;
        }
        let token = secret::<32>().ok()?;
        self.sessions.insert(token.clone(), now + SESSION_TTL);
        Some(token)
    }
}

pub fn pair(code: &str, secure: bool) -> Option<String> {
    let token = credentials().lock().ok()?.exchange(code, Instant::now())?;
    Some(format!(
        "{COOKIE}={token}; Path=/api; HttpOnly; SameSite=Strict; Max-Age={}{}",
        SESSION_TTL.as_secs(),
        if secure { "; Secure" } else { "" }
    ))
}

#[derive(Clone)]
pub struct Session {
    expires: Instant,
    revoked: watch::Receiver<u64>,
}

impl Session {
    pub async fn while_valid(self, stream: impl std::future::Future<Output = ()>) {
        let mut revoked = self.revoked;
        tokio::select! {
            biased;
            _ = revoked.changed() => {},
            _ = tokio::time::sleep_until(self.expires.into()) => {},
            _ = stream => {},
        }
    }
}

pub fn authenticate(headers: &HeaderMap) -> Option<Session> {
    let cookie = headers.get(header::COOKIE)?.to_str().ok()?;
    let token = cookie
        .split(';')
        .filter_map(|p| p.trim().split_once('='))
        .find(|(k, _)| *k == COOKIE)?
        .1;
    let guard = credentials().lock().ok()?;
    let expires = *guard.sessions.get(token)?;
    (expires > Instant::now()).then(|| Session {
        expires,
        revoked: revocation().subscribe(),
    })
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
}

// The listener is always loopback-only. A TLS proxy must overwrite forwarded proto
// and preserve the public Host. Browsers must use that exact origin for writes and WS.
pub fn panel_transport(headers: &HeaderMap, lan: bool, port: u16) -> Option<bool> {
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let authority: axum::http::uri::Authority = host.parse().ok()?;
    let secure = match headers.get("x-forwarded-proto") {
        Some(proto) if proto == "https" && lan => true,
        None if is_loopback_host(authority.host()) && authority.port_u16() == Some(port) => false,
        _ => return None,
    };
    if let Some(origin) = headers.get(header::ORIGIN) {
        let origin = origin.to_str().ok()?;
        let scheme = if secure { "https" } else { "http" };
        let vite = cfg!(debug_assertions)
            && !secure
            && matches!(origin, "http://localhost:1420" | "http://127.0.0.1:1420");
        if !vite && !origin.eq_ignore_ascii_case(&format!("{scheme}://{host}")) {
            return None;
        }
    }
    Some(secure)
}

pub async fn enforce_api_origin(
    State((port, lan)): State<(u16, bool)>,
    req: Request,
    next: Next,
) -> axum::response::Response {
    if panel_transport(req.headers(), lan, port).is_none()
        || (req.method() != Method::GET && !req.headers().contains_key(header::ORIGIN))
        || req
            .headers()
            .get("sec-fetch-site")
            .is_some_and(|h| h == "cross-site")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

pub async fn require_session(mut req: Request, next: Next) -> axum::response::Response {
    let Some(session) = authenticate(req.headers()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    req.extensions_mut().insert(session);
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_expire_are_single_use_and_have_a_guess_limit() {
        let now = Instant::now();
        let fresh = || Credentials {
            code: Some(Code {
                value: "abcd".into(),
                expires: now + Duration::from_secs(1),
                attempts: 2,
            }),
            ..Default::default()
        };
        let mut c = fresh();
        assert!(c.exchange("bad", now).is_none());
        assert!(c.exchange("abcd", now).is_some());
        assert!(c.exchange("abcd", now).is_none());
        let mut c = fresh();
        for _ in 0..2 {
            assert!(c.exchange("bad", now).is_none());
        }
        assert!(c.exchange("abcd", now).is_none());
        assert!(fresh()
            .exchange("abcd", now + Duration::from_secs(1))
            .is_none());
    }
    #[test]
    fn panel_transport_requires_loopback_or_explicit_https_proxy() {
        let mut h = HeaderMap::new();
        h.insert(header::HOST, "localhost:12701".parse().unwrap());
        assert_eq!(panel_transport(&h, false, 12701), Some(false));
        h.insert(header::HOST, "panel.example".parse().unwrap());
        assert_eq!(panel_transport(&h, true, 12701), None);
        h.insert("x-forwarded-proto", "https".parse().unwrap());
        assert_eq!(panel_transport(&h, false, 12701), None);
        h.insert(header::ORIGIN, "https://panel.example".parse().unwrap());
        assert_eq!(panel_transport(&h, true, 12701), Some(true));
        h.insert(header::ORIGIN, "https://elsewhere.example".parse().unwrap());
        assert_eq!(panel_transport(&h, true, 12701), None);
    }

    #[tokio::test]
    async fn expiration_ends_a_pending_stream() {
        let session = Session {
            expires: Instant::now(),
            revoked: revocation().subscribe(),
        };
        tokio::time::timeout(
            Duration::from_secs(1),
            session.while_valid(std::future::pending()),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn paired_session_guards_http_and_notifies_open_streams_on_revocation() {
        use axum::{middleware, routing::get, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route("/state", get(|| async { "ok" }).post(|| async { "ok" }))
            .layer(middleware::from_fn(require_session))
            .layer(middleware::from_fn_with_state(
                (addr.port(), false),
                enforce_api_origin,
            ));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let origin = format!("http://{addr}");
        let url = format!("{origin}/state");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        assert_eq!(
            client.get(&url).send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let code = issue_code().unwrap();
        let cookie = pair(&code, false).unwrap();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        assert!(pair(&code, false).is_none());
        let credential = cookie.split(';').next().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, credential.parse().unwrap());
        let session = authenticate(&headers).unwrap();
        assert_eq!(
            client
                .get(&url)
                .headers(headers.clone())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            client
                .post(&url)
                .headers(headers.clone())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            client
                .post(&url)
                .headers(headers.clone())
                .header(header::ORIGIN, &origin)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
        revoke_web_sessions();
        tokio::time::timeout(
            Duration::from_secs(1),
            session.while_valid(std::future::pending()),
        )
        .await
        .unwrap();
        assert_eq!(
            client
                .get(&url)
                .headers(headers)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let tls_cookie = pair(&issue_code().unwrap(), true).unwrap();
        assert!(tls_cookie.contains("; Secure"));
        server.abort();
    }
}
