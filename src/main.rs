use std::{env, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::Html,
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use reqwest::{Client, header};
use serde::{Deserialize, Serialize};
use tokio::{net::TcpListener, sync::Mutex};

const API: &str = "https://api.github.com";
const GITHUB_OAUTH: &str = "https://github.com/login";

#[derive(Clone)]
struct AppState {
    client: Client,
    client_id: String,
    session: Arc<Mutex<Session>>,
}

#[derive(Default)]
struct Session {
    token: Option<String>,
    device: Option<DeviceSession>,
}

struct DeviceSession {
    device_code: String,
    interval: u64,
    expires_at: DateTime<Utc>,
}

#[derive(Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    interval: Option<u64>,
    expires_in: i64,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

#[derive(Serialize)]
struct DeviceStart {
    user_code: String,
    verification_uri: String,
    interval: u64,
    expires_in: i64,
}

#[derive(Serialize)]
struct AuthState {
    authenticated: bool,
    login: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct User {
    login: String,
}

#[derive(Deserialize, Serialize)]
struct Repo {
    full_name: String,
    name: String,
    private: bool,
    html_url: String,
    description: Option<String>,
    #[serde(default)]
    has_pages: bool,
    updated_at: Option<String>,
}

#[derive(Deserialize)]
struct PagesBuild {
    status: String,
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    error: Option<BuildError>,
}

#[derive(Deserialize)]
struct BuildError {
    message: Option<String>,
}

#[derive(Serialize)]
struct PagesStatus {
    enabled: bool,
    status: Option<String>,
    commit: Option<String>,
    updated_at: Option<String>,
    url: Option<String>,
    error: Option<String>,
}

#[derive(Serialize)]
struct ApiError {
    error: String,
}

fn err(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<ApiError>) {
    (
        status,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

async fn token(state: &AppState) -> Result<String, (StatusCode, Json<ApiError>)> {
    state
        .session
        .lock()
        .await
        .token
        .clone()
        .ok_or_else(|| err(StatusCode::UNAUTHORIZED, "Sign in with GitHub first."))
}

fn gh(state: &AppState, token: &str, url: impl AsRef<str>) -> reqwest::RequestBuilder {
    state
        .client
        .get(url.as_ref())
        .bearer_auth(token)
        .header(header::ACCEPT, "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
}

async fn index() -> Html<&'static str> {
    Html(include_str!("../static/index.html"))
}

async fn auth_state(
    State(state): State<AppState>,
) -> Result<Json<AuthState>, (StatusCode, Json<ApiError>)> {
    let access_token = state.session.lock().await.token.clone();
    let Some(access_token) = access_token else {
        return Ok(Json(AuthState {
            authenticated: false,
            login: None,
        }));
    };
    let response = gh(&state, &access_token, format!("{API}/user"))
        .send()
        .await
        .map_err(|_| err(StatusCode::BAD_GATEWAY, "Could not reach GitHub."))?;
    if !response.status().is_success() {
        state.session.lock().await.token = None;
        return Ok(Json(AuthState {
            authenticated: false,
            login: None,
        }));
    }
    let user: User = response.json().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an unreadable user response.",
        )
    })?;
    Ok(Json(AuthState {
        authenticated: true,
        login: Some(user.login),
    }))
}

async fn start_login(
    State(state): State<AppState>,
) -> Result<Json<DeviceStart>, (StatusCode, Json<ApiError>)> {
    let response = state
        .client
        .post(format!("{GITHUB_OAUTH}/oauth/device/code"))
        .header(header::ACCEPT, "application/json")
        .form(&[
            ("client_id", state.client_id.as_str()),
            ("scope", "repo read:user"),
        ])
        .send()
        .await
        .map_err(|_| err(StatusCode::BAD_GATEWAY, "Could not start GitHub sign-in."))?;
    if !response.status().is_success() {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "GitHub rejected the device login request. Check the OAuth client ID and enable Device Flow.",
        ));
    }
    let device: DeviceCodeResponse = response.json().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an unreadable device code.",
        )
    })?;
    let interval = device.interval.unwrap_or(5);
    state.session.lock().await.device = Some(DeviceSession {
        device_code: device.device_code,
        interval,
        expires_at: Utc::now() + chrono::Duration::seconds(device.expires_in),
    });
    Ok(Json(DeviceStart {
        user_code: device.user_code,
        verification_uri: device.verification_uri,
        interval,
        expires_in: device.expires_in,
    }))
}

async fn poll_login(
    State(state): State<AppState>,
) -> Result<Json<AuthState>, (StatusCode, Json<ApiError>)> {
    let (device_code, interval, expires_at) = {
        let session = state.session.lock().await;
        let Some(device) = &session.device else {
            return Err(err(StatusCode::BAD_REQUEST, "Start sign-in first."));
        };
        (
            device.device_code.clone(),
            device.interval,
            device.expires_at,
        )
    };
    if Utc::now() > expires_at {
        state.session.lock().await.device = None;
        return Err(err(
            StatusCode::GONE,
            "The sign-in code expired. Start again.",
        ));
    }
    tokio::time::sleep(Duration::from_secs(interval)).await;
    let response = state
        .client
        .post(format!("{GITHUB_OAUTH}/oauth/access_token"))
        .header(header::ACCEPT, "application/json")
        .form(&[
            ("client_id", state.client_id.as_str()),
            ("device_code", device_code.as_str()),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ])
        .send()
        .await
        .map_err(|_| err(StatusCode::BAD_GATEWAY, "Could not check GitHub sign-in."))?;
    let result: TokenResponse = response.json().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an unreadable sign-in response.",
        )
    })?;
    if let Some(access_token) = result.access_token {
        let mut session = state.session.lock().await;
        session.token = Some(access_token);
        session.device = None;
        return Ok(Json(AuthState {
            authenticated: true,
            login: None,
        }));
    }
    match result.error.as_deref() {
        Some("authorization_pending") => Ok(Json(AuthState {
            authenticated: false,
            login: None,
        })),
        Some("slow_down") => {
            if let Some(device) = state.session.lock().await.device.as_mut() {
                device.interval += 5;
            }
            Ok(Json(AuthState {
                authenticated: false,
                login: None,
            }))
        }
        Some("access_denied") => Err(err(StatusCode::FORBIDDEN, "GitHub sign-in was denied.")),
        Some("expired_token") => Err(err(
            StatusCode::GONE,
            "The sign-in code expired. Start again.",
        )),
        Some(_) => Err(err(
            StatusCode::BAD_GATEWAY,
            result
                .error_description
                .unwrap_or_else(|| "GitHub sign-in failed.".to_string()),
        )),
        None => Err(err(
            StatusCode::BAD_GATEWAY,
            "GitHub did not return a sign-in token.",
        )),
    }
}

async fn logout(State(state): State<AppState>) -> StatusCode {
    *state.session.lock().await = Session::default();
    StatusCode::NO_CONTENT
}

async fn repositories(
    State(state): State<AppState>,
) -> Result<Json<Vec<Repo>>, (StatusCode, Json<ApiError>)> {
    let token = token(&state).await?;
    let response = gh(&state, &token, format!("{API}/user/repos"))
        .query(&[
            ("per_page", "100"),
            ("sort", "updated"),
            ("affiliation", "owner,collaborator,organization_member"),
        ])
        .send()
        .await
        .map_err(|_| {
            err(
                StatusCode::BAD_GATEWAY,
                "Could not load repositories from GitHub.",
            )
        })?;
    if !response.status().is_success() {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "GitHub could not list repositories for this account.",
        ));
    }
    let repos: Vec<Repo> = response.json().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an unreadable repository list.",
        )
    })?;
    Ok(Json(repos))
}

async fn pages_status(
    State(state): State<AppState>,
    Path((owner, repo)): Path<(String, String)>,
) -> Result<Json<PagesStatus>, (StatusCode, Json<ApiError>)> {
    let token = token(&state).await?;
    if owner.is_empty() || repo.is_empty() || owner.contains('/') || repo.contains('/') {
        return Err(err(StatusCode::BAD_REQUEST, "Invalid repository name."));
    }
    let base = format!("{API}/repos/{owner}/{repo}/pages");
    let site_response = gh(&state, &token, &base).send().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "Could not reach the GitHub Pages API.",
        )
    })?;
    if site_response.status() == StatusCode::NOT_FOUND {
        return Ok(Json(PagesStatus {
            enabled: false,
            status: None,
            commit: None,
            updated_at: None,
            url: None,
            error: None,
        }));
    }
    if !site_response.status().is_success() {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "GitHub could not read Pages settings for this repository.",
        ));
    }
    #[derive(Deserialize)]
    struct Site {
        html_url: Option<String>,
    }
    let site: Site = site_response.json().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an unreadable Pages response.",
        )
    })?;
    let response = gh(&state, &token, format!("{base}/builds/latest"))
        .send()
        .await
        .map_err(|_| {
            err(
                StatusCode::BAD_GATEWAY,
                "Could not load the latest Pages build.",
            )
        })?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(Json(PagesStatus {
            enabled: true,
            status: Some("unknown".into()),
            commit: None,
            updated_at: None,
            url: site.html_url,
            error: None,
        }));
    }
    if !response.status().is_success() {
        return Err(err(
            StatusCode::BAD_GATEWAY,
            "GitHub could not read the latest Pages build.",
        ));
    }
    let build: PagesBuild = response.json().await.map_err(|_| {
        err(
            StatusCode::BAD_GATEWAY,
            "GitHub returned an unreadable build response.",
        )
    })?;
    Ok(Json(PagesStatus {
        enabled: true,
        status: Some(build.status),
        commit: build.commit,
        updated_at: build.updated_at,
        url: site.html_url,
        error: build.error.and_then(|e| e.message),
    }))
}

#[tokio::main]
async fn main() {
    let client_id = env::var("GITHUB_CLIENT_ID")
        .expect("Set GITHUB_CLIENT_ID to your GitHub OAuth App client ID");
    let client = Client::builder()
        .user_agent("pages-watch/0.1.0")
        .build()
        .expect("create HTTP client");
    let state = AppState {
        client,
        client_id,
        session: Arc::new(Mutex::new(Session::default())),
    };
    let app = Router::new()
        .route("/", get(index))
        .route("/api/auth", get(auth_state))
        .route("/api/login", post(start_login))
        .route("/api/login/poll", post(poll_login))
        .route("/api/logout", post(logout))
        .route("/api/repos", get(repositories))
        .route("/api/pages/{owner}/{repo}", get(pages_status))
        .with_state(state);
    let listener = TcpListener::bind("127.0.0.1:8787")
        .await
        .expect("bind localhost:8787");
    println!("Pages Watch is ready at http://127.0.0.1:8787");
    axum::serve(listener, app).await.expect("serve app");
}
