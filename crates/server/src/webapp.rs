//! FireDrone: serving the built web app (`--static-dir`), the links to
//! other tools that its navigation shows (`--nav-link`), display names
//! for vehicle names (`--vehicle-names-url`), and the AI notes on flights
//! that FireDrone Fleet writes (`--notes-url`).

use axum::{
    extract::{Path as UrlPath, Request, State},
    http::{header, HeaderValue},
    middleware::{self, Next},
    response::Response,
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tower_http::services::{ServeDir, ServeFile};
use uuid::Uuid;

/// A link to another tool, shown in the web app's navigation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct NavLink {
    pub name: String,
    pub url: String,
}

impl std::str::FromStr for NavLink {
    type Err = String;

    /// `Name=https://host/path`
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let (name, url) = s
            .split_once('=')
            .ok_or_else(|| format!("expected NAME=URL, got {s:?}"))?;
        let (name, url) = (name.trim(), url.trim());
        if name.is_empty() {
            return Err(format!("no name before '=' in {s:?}"));
        }
        // Only web links: the URL ends up in an href.
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(format!(
                "{name}: the URL must start with https:// or http://"
            ));
        }
        Ok(NavLink {
            name: name.to_string(),
            url: url.to_string(),
        })
    }
}

/// `GET /api/nav-links`, `GET /api/vehicle-names`, plus the web app from
/// `static_dir` for every other path that no API route takes. Merge it into
/// [`crate::build_router`]'s router.
pub fn router(
    static_dir: Option<&Path>,
    nav_links: Vec<NavLink>,
    vehicle_names_url: Option<String>,
) -> Router {
    router_with_names(
        static_dir,
        nav_links,
        Arc::new(VehicleNames::new(vehicle_names_url)),
    )
}

/// Same as [`router`], with display names shared with other routes (the MCP
/// endpoint).
pub fn router_with_names(
    static_dir: Option<&Path>,
    nav_links: Vec<NavLink>,
    names: Arc<VehicleNames>,
) -> Router {
    let mut app = Router::new()
        .route(
            "/api/nav-links",
            get(move || std::future::ready(Json(nav_links.clone()))),
        )
        .route("/api/vehicle-names", get(vehicle_names).with_state(names));
    if let Some(dir) = static_dir {
        // Hashed build output: a missing file is a 404, not index.html, so
        // that no page gets cached under an asset's name.
        let immutable = dir.join("_app").join("immutable");
        // Paths that are neither an API route nor a file get index.html, so
        // client-side routes work on reload.
        let index = ServeFile::new(dir.join("index.html"));
        app = app
            .nest_service("/_app/immutable", ServeDir::new(immutable))
            .fallback_service(ServeDir::new(dir).fallback(index));
    }
    app.layer(middleware::from_fn(cache_control))
}

/// How long fetched display names are used before asking again.
const NAMES_TTL: Duration = Duration::from_secs(60);

/// Display names for vehicle names, e.g. {"fd-0003": "Dev Drone 1"}, read from
/// a URL that answers with such a JSON object (FireDrone Fleet's
/// /api/drone-names). Kept for [`NAMES_TTL`]; if the URL doesn't answer, the
/// last names (or none) are used until the next try.
pub type Names = Arc<HashMap<String, String>>;

pub struct VehicleNames {
    url: Option<String>,
    client: reqwest::Client,
    /// When the names were fetched, and the names
    cache: Mutex<Option<(Instant, Names)>>,
}

impl VehicleNames {
    pub fn new(url: Option<String>) -> Self {
        VehicleNames {
            url,
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .expect("HTTP client"),
            cache: Mutex::new(None),
        }
    }

    pub async fn get(&self) -> Names {
        let Some(url) = &self.url else {
            return Arc::default();
        };
        let mut cache = self.cache.lock().await;
        if let Some((at, names)) = cache.as_ref() {
            if at.elapsed() < NAMES_TTL {
                return names.clone();
            }
        }
        let names = match self.fetch(url).await {
            Ok(names) => Arc::new(names),
            Err(e) => {
                tracing::warn!("vehicle names from {url}: {e}");
                cache.as_ref().map(|(_, n)| n.clone()).unwrap_or_default()
            }
        };
        *cache = Some((Instant::now(), names.clone()));
        names
    }

    async fn fetch(&self, url: &str) -> Result<HashMap<String, String>, reqwest::Error> {
        let body: HashMap<String, serde_json::Value> = self
            .client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        // only text names
        Ok(body
            .into_iter()
            .filter_map(|(id, name)| Some((id, name.as_str()?.to_string())))
            .collect())
    }
}

/// `GET /api/vehicle-names`: {vehicle name: display name}, `{}` without
/// `--vehicle-names-url`.
async fn vehicle_names(State(names): State<Arc<VehicleNames>>) -> Json<HashMap<String, String>> {
    Json((*names.get().await).clone())
}

/// The AI note on one flight, as FireDrone Fleet hands it out
/// (`/api/flight-notes/<log id>`): what Claude made of the flight's flags and
/// numbers, already checked by fleet against the flight's data. Only these
/// fields are passed on to the web app; anything else fleet sends is dropped.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct FlightNote {
    /// nothing_notable, worth_a_look or problem
    pub verdict: String,
    #[serde(default)]
    pub verdict_text: String,
    pub headline: String,
    #[serde(default)]
    pub findings: Vec<NoteFinding>,
    #[serde(default)]
    pub suggestions: Vec<NoteSuggestion>,
    #[serde(default)]
    pub model: String,
    /// Unix seconds
    #[serde(default)]
    pub written_at: i64,
    /// The drone's page in fleet, where the note is shown with what it was
    /// written from. Passed on only if it is a web link.
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct NoteFinding {
    pub title: String,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub explanation: String,
    #[serde(default)]
    pub check: String,
    /// The numbers, messages and changes of the flight the finding is about
    #[serde(default)]
    pub evidence: Vec<NoteEvidence>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct NoteEvidence {
    pub label: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub more: String,
}

/// A parameter change the note suggests. Never applied by anything.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct NoteSuggestion {
    pub parameter: String,
    #[serde(default)]
    pub current: String,
    #[serde(default)]
    pub suggested: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub confidence: String,
}

/// Where the notes come from: `<url>/<log id>` answers with a [`FlightNote`],
/// or 404 if the log has none (FireDrone Fleet on the Docker network). Asked
/// each time a log's page is opened; nothing is kept here.
pub struct FlightNotes {
    url: Option<String>,
    client: reqwest::Client,
}

impl FlightNotes {
    pub fn new(url: Option<String>) -> Self {
        FlightNotes {
            url: url.map(|u| u.trim_end_matches('/').to_string()),
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .expect("HTTP client"),
        }
    }

    /// The note on this log, if there is one. No note, no `--notes-url` and
    /// fleet not answering all look the same to the page: it shows none.
    pub async fn get(&self, id: Uuid) -> Option<FlightNote> {
        let url = format!("{}/{id}", self.url.as_ref()?);
        let res = match self.client.get(&url).send().await {
            Ok(res) => res,
            Err(e) => {
                tracing::warn!("flight note from {url}: {e}");
                return None;
            }
        };
        if res.status() == reqwest::StatusCode::NOT_FOUND {
            return None;
        }
        let note = match res.error_for_status() {
            Ok(res) => res.json::<FlightNote>().await,
            Err(e) => Err(e),
        };
        match note {
            Ok(mut note) => {
                // the URL ends up in an href
                note.url = note
                    .url
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
                Some(note)
            }
            Err(e) => {
                tracing::warn!("flight note from {url}: {e}");
                None
            }
        }
    }
}

/// `GET /api/logs/{id}/note`: the AI note on the log, or `null`. Merge it
/// into the app's router next to [`router`].
pub fn notes_router(notes: Arc<FlightNotes>) -> Router {
    Router::new()
        .route("/api/logs/{id}/note", get(flight_note).with_state(notes))
        .layer(middleware::from_fn(cache_control))
}

async fn flight_note(
    State(notes): State<Arc<FlightNotes>>,
    UrlPath(id): UrlPath<Uuid>,
) -> Json<Option<FlightNote>> {
    Json(notes.get(id).await)
}

/// Files under `/_app/immutable/` have the content hash in their name and can
/// be cached for good. Everything else (index.html above all) is revalidated
/// on each load, so a new version shows up without a forced reload.
async fn cache_control(req: Request, next: Next) -> Response {
    let immutable = req.uri().path().starts_with("/_app/immutable/");
    let mut res = next.run(req).await;
    let value = if immutable && res.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    res
}

#[cfg(test)]
mod tests {
    use super::NavLink;

    #[test]
    fn parses_nav_links() {
        assert_eq!(
            " Fleet = https://fleet.example.com/drones ".parse::<NavLink>(),
            Ok(NavLink {
                name: "Fleet".into(),
                url: "https://fleet.example.com/drones".into()
            })
        );
        // '=' in the URL stays in the URL
        assert_eq!(
            "Docs=https://example.com/?a=b"
                .parse::<NavLink>()
                .unwrap()
                .url,
            "https://example.com/?a=b"
        );
        assert!("https://fleet.example.com".parse::<NavLink>().is_err());
        assert!("=https://fleet.example.com".parse::<NavLink>().is_err());
        assert!("Fleet=javascript:alert(1)".parse::<NavLink>().is_err());
        assert!("Fleet=fleet.example.com".parse::<NavLink>().is_err());
    }
}
