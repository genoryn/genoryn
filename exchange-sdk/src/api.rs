//! The local JSON API. Bound to 127.0.0.1 by default; every request needs the bearer
//! token; bodies and the request rate are limited; requests that make the node verify a
//! proof run a few at a time.

use crate::config::ApiConfig;
use crate::secrets::ct_eq;
use crate::service::{Service, brief, error_code};
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// A token bucket.
struct Bucket {
    state: Mutex<(f64, Instant)>,
    rate: f64,
    burst: f64,
}

impl Bucket {
    fn new(rate: u32, burst: u32) -> Self {
        Self {
            state: Mutex::new((f64::from(burst), Instant::now())),
            rate: f64::from(rate),
            burst: f64::from(burst),
        }
    }

    fn take(&self) -> bool {
        let mut b = self.state.lock();
        let now = Instant::now();
        let refill = now.duration_since(b.1).as_secs_f64() * self.rate;
        b.0 = (b.0 + refill).min(self.burst);
        b.1 = now;
        if b.0 >= 1.0 {
            b.0 -= 1.0;
            true
        } else {
            false
        }
    }
}

/// Token check, then rate limit, in front of every route. Requests without the token use
/// a bucket of their own, so they can never use up the back office's budget.
pub struct Guard {
    token: Zeroizing<String>,
    authed: Bucket,
    strangers: Bucket,
}

impl Guard {
    pub fn new(token: Zeroizing<String>, rate_per_sec: u32, burst: u32) -> anyhow::Result<Self> {
        anyhow::ensure!(
            token.len() >= 32,
            "the API token must have at least 32 characters (genoryn-exchange init makes one)"
        );
        Ok(Self {
            token,
            authed: Bucket::new(rate_per_sec, burst),
            strangers: Bucket::new(5, 10),
        })
    }
}

fn err(status: StatusCode, code: &str, msg: &str) -> Response {
    (status, Json(json!({ "error": msg, "code": code }))).into_response()
}

fn rate_limited() -> Response {
    err(
        StatusCode::TOO_MANY_REQUESTS,
        "RATE_LIMITED",
        "too many requests",
    )
}

async fn guard(State(g): State<Arc<Guard>>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| ct_eq(t.as_bytes(), g.token.as_bytes()));
    if !ok {
        if !g.strangers.take() {
            return rate_limited();
        }
        return err(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
            "a valid bearer token is required",
        );
    }
    if !g.authed.take() {
        return rate_limited();
    }
    next.run(req).await
}

/// Applies the limits and the guard to `routes`.
pub fn protect(routes: Router, g: Arc<Guard>, c: &ApiConfig) -> Router {
    routes
        .layer(axum::middleware::from_fn_with_state(g, guard))
        .layer(DefaultBodyLimit::max(c.max_body_bytes))
        .layer(tower_http::limit::RequestBodyLimitLayer::new(
            c.max_body_bytes,
        ))
        .layer(tower_http::timeout::TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(c.request_timeout_secs),
        ))
}

pub struct ApiState {
    pub svc: Arc<Service>,
    heavy: tokio::sync::Semaphore,
}

type S = State<Arc<ApiState>>;

fn from_anyhow(e: anyhow::Error) -> Response {
    let full = brief(&e);
    let (code, msg) = error_code(&full);
    let status = match code {
        "INVALID" => StatusCode::BAD_REQUEST,
        "NOT_FOUND" => StatusCode::NOT_FOUND,
        "CONFLICT" | "REPLAY" => StatusCode::CONFLICT,
        "BUSY" => StatusCode::SERVICE_UNAVAILABLE,
        "EXPIRED" => StatusCode::GONE,
        "REJECTED" | "NOT_YET" => StatusCode::UNPROCESSABLE_ENTITY,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    if status == StatusCode::INTERNAL_SERVER_ERROR {
        tracing::warn!("API request failed: {full}");
    }
    err(status, code, msg)
}

/// Runs blocking work (database, wallet, node) off the async threads.
async fn blocking<T: Send + 'static>(
    st: &Arc<ApiState>,
    heavy: bool,
    f: impl FnOnce(&Service) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Box<Response>> {
    let _permit = if heavy {
        Some(st.heavy.try_acquire().map_err(|_| {
            Box::new(err(
                StatusCode::SERVICE_UNAVAILABLE,
                "BUSY",
                "busy verifying other proofs; try again",
            ))
        })?)
    } else {
        None
    };
    let svc = st.svc.clone();
    tokio::task::spawn_blocking(move || f(&svc))
        .await
        .map_err(|_| {
            Box::new(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "INTERNAL",
                "internal error",
            ))
        })?
        .map_err(|e| Box::new(from_anyhow(e)))
}

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, Box<Response>> {
    b.map(|Json(v)| v)
        .map_err(|e| Box::new(err(StatusCode::BAD_REQUEST, "INVALID", &e.body_text())))
}

pub fn router(svc: Arc<Service>, token: Zeroizing<String>) -> anyhow::Result<Router> {
    let c = svc.cfg.api.clone();
    let g = Arc::new(Guard::new(token, c.rate_per_sec, c.rate_burst)?);
    let st = Arc::new(ApiState {
        svc,
        heavy: tokio::sync::Semaphore::new(c.max_heavy),
    });
    let routes = Router::new()
        .route("/health", get(health))
        .route("/deposits", get(deposits))
        .route("/deposits/unknown", get(unknown))
        .route("/deposits/assign", post(assign))
        .route("/references", post(references))
        .route("/withdrawals", post(new_withdrawal))
        .route("/withdrawals/{id}", get(withdrawal))
        .route("/withdrawals/{id}/cancel", post(cancel_withdrawal))
        .route("/withdrawals/{id}/resolve", post(resolve_withdrawal))
        .route("/admin/accept-database", post(accept_database))
        .route("/proofs/verify", post(verify_proof))
        .route("/challenges", post(new_challenge))
        .route("/challenges/verify", post(verify_challenge))
        .fallback(|| async { err(StatusCode::NOT_FOUND, "NOT_FOUND", "no such endpoint") })
        .with_state(st);
    Ok(protect(routes, g, &c))
}

async fn health(State(st): S) -> Response {
    match blocking(&st, false, |s| s.health()).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DepositsQuery {
    #[serde(default)]
    since: u64,
    #[serde(default = "default_limit")]
    limit: usize,
    #[serde(default)]
    status: Option<String>,
}

fn default_limit() -> usize {
    100
}

async fn deposits(State(st): S, q: Result<Query<DepositsQuery>, QueryRejection>) -> Response {
    let q = match q {
        Ok(Query(q)) => q,
        Err(e) => return err(StatusCode::BAD_REQUEST, "INVALID", &e.body_text()),
    };
    let status = match q.status.as_deref().map(crate::db::DepositStatus::parse) {
        Some(None) => return err(StatusCode::BAD_REQUEST, "INVALID", "unknown status"),
        Some(s) => s,
        None => None,
    };
    let r = blocking(&st, false, move |s| {
        Ok((s.deposits(q.since, q.limit, status)?, s.db_id()?))
    })
    .await;
    match r {
        Ok((v, db_id)) => {
            let next = v.last().map_or(q.since, |d| d.seq);
            Json(json!({ "deposits": v, "next_since": next, "db_id": db_id })).into_response()
        }
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitQuery {
    #[serde(default = "default_limit")]
    limit: usize,
}

async fn unknown(State(st): S, q: Result<Query<LimitQuery>, QueryRejection>) -> Response {
    let limit = match q {
        Ok(Query(q)) => q.limit,
        Err(e) => return err(StatusCode::BAD_REQUEST, "INVALID", &e.body_text()),
    };
    match blocking(&st, false, move |s| s.unknown_deposits(limit)).await {
        Ok(v) => Json(json!({ "deposits": v })).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AssignReq {
    txid: String,
    output: u8,
    account: String,
    operator: String,
    /// The customer's payment proof for exactly this txid and output.
    proof: String,
}

async fn assign(State(st): S, b: Result<Json<AssignReq>, JsonRejection>) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, true, move |s| {
        s.assign_deposit(&b.txid, b.output, &b.account, &b.operator, &b.proof)
    })
    .await
    {
        Ok(d) => Json(json!({ "deposit": d })).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RefReq {
    account: String,
}

async fn references(State(st): S, b: Result<Json<RefReq>, JsonRejection>) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    let account = b.account.clone();
    match blocking(&st, false, move |s| s.reference(&b.account)).await {
        Ok((r, created)) => {
            Json(json!({ "account": account, "reference": r, "created": created })).into_response()
        }
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WithdrawalReq {
    id: String,
    address: String,
    /// krypton (1 GNR = 100,000,000).
    amount: u64,
    #[serde(default)]
    memo: String,
}

async fn new_withdrawal(State(st): S, b: Result<Json<WithdrawalReq>, JsonRejection>) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, false, move |s| {
        s.request_withdrawal(&b.id, &b.address, b.amount, &b.memo)
    })
    .await
    {
        Ok((w, created)) => {
            let code = if created {
                StatusCode::ACCEPTED
            } else {
                StatusCode::OK
            };
            (
                code,
                Json(json!({ "withdrawal": w.view(), "created": created })),
            )
                .into_response()
        }
        Err(r) => *r,
    }
}

async fn withdrawal(State(st): S, Path(id): Path<String>) -> Response {
    match blocking(&st, false, move |s| s.withdrawal(&id)).await {
        Ok(w) => Json(json!({ "withdrawal": w.view() })).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorReq {
    operator: String,
}

async fn cancel_withdrawal(
    State(st): S,
    Path(id): Path<String>,
    b: Result<Json<OperatorReq>, JsonRejection>,
) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, false, move |s| s.cancel_withdrawal(&id, &b.operator)).await {
        Ok(w) => Json(json!({ "withdrawal": w.view() })).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResolveReq {
    operator: String,
    #[serde(default)]
    paid_by: Option<String>,
    #[serde(default)]
    not_paid_by: Option<Vec<String>>,
}

async fn resolve_withdrawal(
    State(st): S,
    Path(id): Path<String>,
    b: Result<Json<ResolveReq>, JsonRejection>,
) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, false, move |s| {
        s.resolve_withdrawal(
            &id,
            &b.operator,
            b.paid_by.as_deref(),
            b.not_paid_by.as_deref(),
        )
    })
    .await
    {
        Ok(w) => Json(json!({ "withdrawal": w.view() })).into_response(),
        Err(r) => *r,
    }
}

async fn accept_database(State(st): S, b: Result<Json<OperatorReq>, JsonRejection>) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, false, move |s| s.accept_database(&b.operator)).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProofReq {
    proof: String,
}

async fn verify_proof(State(st): S, b: Result<Json<ProofReq>, JsonRejection>) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, true, move |s| s.verify_proof(&b.proof)).await {
        Ok(v) => Json(v).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct ChallengeReq {
    #[serde(default)]
    label: Option<String>,
}

async fn new_challenge(State(st): S, b: Result<Json<ChallengeReq>, JsonRejection>) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, false, move |s| s.issue_challenge(b.label.as_deref())).await {
        Ok(v) => (StatusCode::CREATED, Json(v)).into_response(),
        Err(r) => *r,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChallengeVerifyReq {
    challenge: String,
    proof: String,
}

async fn verify_challenge(
    State(st): S,
    b: Result<Json<ChallengeVerifyReq>, JsonRejection>,
) -> Response {
    let b = match body(b) {
        Ok(b) => b,
        Err(r) => return *r,
    };
    match blocking(&st, true, move |s| {
        s.verify_challenge(&b.challenge, &b.proof)
    })
    .await
    {
        Ok(v) => Json::<Value>(v).into_response(),
        Err(r) => *r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    fn app(rate: u32, burst: u32) -> Router {
        let c = ApiConfig {
            rate_per_sec: rate,
            rate_burst: burst,
            max_body_bytes: 1024,
            ..Default::default()
        };
        let g = Arc::new(Guard::new(Zeroizing::new("t".repeat(40)), rate, burst).unwrap());
        protect(
            Router::new().route("/x", post(|b: String| async move { b.len().to_string() })),
            g,
            &c,
        )
    }

    fn req(token: Option<&str>, body: String) -> Request {
        let mut r = axum::http::Request::post("/x");
        if let Some(t) = token {
            r = r.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        r.body(Body::from(body)).unwrap()
    }

    #[tokio::test]
    async fn token_is_required() {
        let a = app(100, 100);
        let good = "t".repeat(40);
        assert_eq!(
            a.clone()
                .oneshot(req(None, "a".into()))
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            a.clone()
                .oneshot(req(Some("wrong"), "a".into()))
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            a.clone()
                .oneshot(req(Some(&"t".repeat(41)), "a".into()))
                .await
                .unwrap()
                .status(),
            401
        );
        assert_eq!(
            a.oneshot(req(Some(&good), "a".into()))
                .await
                .unwrap()
                .status(),
            200
        );
    }

    #[tokio::test]
    async fn bodies_and_rates_are_limited() {
        let good = "t".repeat(40);
        let a = app(100, 100);
        assert_eq!(
            a.oneshot(req(Some(&good), "x".repeat(4096)))
                .await
                .unwrap()
                .status(),
            413
        );
        let a = app(1, 3);
        let mut codes = Vec::new();
        for _ in 0..5 {
            codes.push(
                a.clone()
                    .oneshot(req(Some(&good), "a".into()))
                    .await
                    .unwrap()
                    .status()
                    .as_u16(),
            );
        }
        assert_eq!(&codes[..3], &[200, 200, 200]);
        assert!(codes[3..].iter().all(|c| *c == 429), "{codes:?}");
    }

    #[tokio::test]
    async fn requests_without_the_token_cannot_use_up_the_budget() {
        let good = "t".repeat(40);
        let a = app(1, 3);
        let mut strangers = Vec::new();
        for _ in 0..30 {
            strangers.push(
                a.clone()
                    .oneshot(req(None, "a".into()))
                    .await
                    .unwrap()
                    .status()
                    .as_u16(),
            );
        }
        assert!(
            strangers.contains(&401) && strangers.contains(&429),
            "{strangers:?}"
        );
        for _ in 0..3 {
            assert_eq!(
                a.clone()
                    .oneshot(req(Some(&good), "a".into()))
                    .await
                    .unwrap()
                    .status(),
                200,
                "the back office keeps its whole budget"
            );
        }
    }

    #[test]
    fn short_tokens_are_refused() {
        assert!(Guard::new(Zeroizing::new("short".into()), 1, 1).is_err());
    }
}
