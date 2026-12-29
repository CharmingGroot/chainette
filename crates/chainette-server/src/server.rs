use std::convert::Infallible;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{ALLOW, CONTENT_TYPE, HeaderName, HeaderValue, RETRY_AFTER};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use tokio::net::TcpListener;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep, timeout};

use crate::arguments::Limits;
use crate::evaluate::{self, Answer};
use crate::parameters::Parameters;
use crate::rule_sets::{RuleSet, RuleSets};

const RULES_DIGEST: HeaderName = HeaderName::from_static("chainette-rules-digest");
const SKIPPED_RULES: HeaderName = HeaderName::from_static("chainette-skipped-rules");
const EXCLUDED_LINES: HeaderName = HeaderName::from_static("chainette-excluded-lines");

const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
const ACCEPT_RETRY: Duration = Duration::from_millis(100);
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);

struct State {
    rule_sets: Arc<RuleSets>,
    limits: Limits,
    requests: Arc<Semaphore>,
}

/// The evaluation that a request asks for.
enum Task {
    Run(Arc<RuleSet>, Parameters),
    Explain(Arc<RuleSet>, Parameters),
    Check,
    Diff,
}

/// Accepts connections until SIGTERM or an interrupt, and then waits for the active requests up
/// to the time limit.
pub async fn serve(listener: TcpListener, rule_sets: Arc<RuleSets>, limits: Limits) {
    let state = Arc::new(State {
        rule_sets,
        limits,
        requests: Arc::new(Semaphore::new(limits.max_requests)),
    });
    let graceful = GracefulShutdown::new();
    let mut shutdown = pin!(shutdown_signal());
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            () = &mut shutdown => break,
        };
        let Ok((stream, _)) = accepted else {
            sleep(ACCEPT_RETRY).await;
            continue;
        };
        let state = Arc::clone(&state);
        let service = service_fn(move |request| {
            let state = Arc::clone(&state);
            async move { Ok::<_, Infallible>(route(&state, request).await) }
        });
        let connection = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(HEADER_TIMEOUT)
            .serve_connection(TokioIo::new(stream), service);
        let connection = graceful.watch(connection);
        tokio::spawn(async move {
            let _ = connection.await;
        });
    }
    drop(listener);
    let _ = timeout(limits.timeout + SHUTDOWN_GRACE, graceful.shutdown()).await;
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn route(state: &State, request: Request<Incoming>) -> Response<Full<Bytes>> {
    let path = request.uri().path();
    let is_health = matches!(path, "/healthz" | "/readyz");
    let (allowed, name) = match path.strip_prefix("/v1/") {
        _ if is_health => (Method::GET, None),
        Some("check" | "diff") => (Method::POST, None),
        Some(path) if path.starts_with("run/") || path.starts_with("explain/") => {
            (Method::POST, path.split_once('/'))
        }
        _ => return failed(StatusCode::NOT_FOUND, "the path does not exist"),
    };
    if request.method() != allowed {
        let mut response = failed(
            StatusCode::METHOD_NOT_ALLOWED,
            format!("the path accepts only {allowed}"),
        );
        let allowed = HeaderValue::from_static(if is_health { "GET" } else { "POST" });
        response.headers_mut().insert(ALLOW, allowed);
        return response;
    }
    if is_health {
        let mut response = Response::new(Full::from("ok\n"));
        let text = HeaderValue::from_static("text/plain; charset=utf-8");
        response.headers_mut().insert(CONTENT_TYPE, text);
        return response;
    }
    let query = request.uri().query();
    let task = match name {
        None if query.is_some_and(|query| !query.is_empty()) => {
            return failed(StatusCode::BAD_REQUEST, "the path accepts no parameters");
        }
        None if path == "/v1/diff" => Task::Diff,
        None => Task::Check,
        Some((action, name)) => {
            let Some(rule_set) = state.rule_sets.get(name) else {
                return failed(
                    StatusCode::NOT_FOUND,
                    format!("rules `{name}` do not exist"),
                );
            };
            let explains = action == "explain";
            match Parameters::read(query, explains, state.limits.max_comparisons) {
                Err(error) => return failed(StatusCode::BAD_REQUEST, error),
                Ok(parameters) if explains => Task::Explain(rule_set, parameters),
                Ok(parameters) => Task::Run(rule_set, parameters),
            }
        }
    };
    let Ok(permit) = Arc::clone(&state.requests).try_acquire_owned() else {
        let mut response = failed(
            StatusCode::SERVICE_UNAVAILABLE,
            "the maximum number of simultaneous evaluations is reached",
        );
        let headers = response.headers_mut();
        headers.insert(RETRY_AFTER, HeaderValue::from_static("1"));
        return response;
    };
    let answer = answer(
        request.into_body(),
        state.limits.max_body_bytes,
        task,
        permit,
    );
    match timeout(state.limits.timeout, answer).await {
        Ok(answer) => response(answer),
        Err(_) => failed(
            StatusCode::SERVICE_UNAVAILABLE,
            format!(
                "the request exceeds the time limit of {} s",
                state.limits.timeout.as_secs()
            ),
        ),
    }
}

/// Reads the body and evaluates it. An evaluation continues after the time limit and keeps its
/// permit until it is complete.
async fn answer(body: Incoming, limit: usize, task: Task, permit: OwnedSemaphorePermit) -> Answer {
    let too_large = || {
        let message = format!("the request body is larger than {limit} bytes");
        Answer::error(StatusCode::PAYLOAD_TOO_LARGE, message)
    };
    if usize::try_from(body.size_hint().lower()).map_or(true, |size| size > limit) {
        return too_large();
    }
    let body = match Limited::new(body, limit).collect().await {
        Ok(body) => body.to_bytes(),
        Err(error) if error.is::<LengthLimitError>() => return too_large(),
        Err(_) => {
            let message = "the request body cannot be read";
            return Answer::error(StatusCode::BAD_REQUEST, message);
        }
    };
    let evaluation = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match task {
            Task::Run(rule_set, parameters) => evaluate::run(&rule_set, &parameters, &body),
            Task::Explain(rule_set, parameters) => evaluate::explain(&rule_set, &parameters, &body),
            Task::Check => evaluate::check(&body),
            Task::Diff => evaluate::diff(&body),
        }
    });
    evaluation.await.unwrap_or_else(|_| {
        let message = "the evaluation has failed because of an internal error";
        Answer::error(StatusCode::INTERNAL_SERVER_ERROR, message)
    })
}

fn failed(status: StatusCode, message: impl Into<String>) -> Response<Full<Bytes>> {
    response(Answer::error(status, message))
}

fn response(answer: Answer) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::from(answer.body));
    *response.status_mut() = answer.status;
    let headers = response.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    if let Some(digest) = answer.digest.and_then(|digest| digest.try_into().ok()) {
        headers.insert(RULES_DIGEST, digest);
    }
    for (name, number) in [
        (SKIPPED_RULES, answer.skipped_rules),
        (EXCLUDED_LINES, answer.excluded_lines),
    ] {
        if let Some(number) = number {
            headers.insert(name, number.into());
        }
    }
    response
}
