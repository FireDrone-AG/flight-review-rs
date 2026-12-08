use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

use flight_review_server::{db, storage::FileStorage, webapp, AppState};

#[derive(Parser)]
#[command(version, about = "Flight Review v2 server")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
// Parsed once at startup; boxing the big variant buys nothing.
#[allow(clippy::large_enum_variant)]
enum Command {
    /// Start the HTTP server
    Serve(ServeConfig),
    /// Import logs from a v1 Flight Review database
    Migrate(MigrateConfig),
}

#[derive(Args)]
struct ServeConfig {
    /// Database connection URL
    #[arg(long, default_value = "sqlite:///data/flight-review.db")]
    db: String,

    /// Object-storage URL (file:// or s3://)
    #[arg(long, default_value = "file:///data/files")]
    storage: String,

    /// Port to listen on
    #[arg(long, default_value_t = 8080)]
    port: u16,

    /// Host / bind address
    #[arg(long, default_value = "0.0.0.0")]
    host: String,

    /// Prefix where v1 .ulg files live in storage (e.g., `flight_review/log_files`).
    /// Enables lazy conversion of unconverted logs on first view.
    #[arg(long)]
    v1_ulg_prefix: Option<String>,

    /// Mapbox access token for reverse geocoding uploaded logs.
    /// Can also be set via the MAPBOX_ACCESS_TOKEN environment variable.
    #[arg(long, env = "MAPBOX_ACCESS_TOKEN")]
    mapbox_token: Option<String>,

    /// Directory with the built frontend (`frontend/build`). When set, the
    /// server also serves the web app; paths that are neither an API route
    /// nor a file get `index.html`, so client-side routes work on reload.
    #[arg(long, env = "FLIGHT_REVIEW_STATIC_DIR")]
    static_dir: Option<PathBuf>,

    /// Take each upload's vehicle name from this request header instead of
    /// the form field (e.g. `X-Drone-Id`). Only safe behind a reverse proxy
    /// that authenticates uploaders, sets the header and strips it from
    /// incoming requests.
    #[arg(long, env = "FLIGHT_REVIEW_VEHICLE_NAME_HEADER")]
    vehicle_name_header: Option<String>,

    /// Link to another tool in the web app's navigation, as NAME=URL (e.g.
    /// `Fleet=https://fleet.example.com`). Repeat the flag for more links;
    /// FLIGHT_REVIEW_NAV_LINKS takes them comma-separated.
    #[arg(
        long = "nav-link",
        env = "FLIGHT_REVIEW_NAV_LINKS",
        value_delimiter = ','
    )]
    nav_links: Vec<webapp::NavLink>,

    /// URL of a JSON object {vehicle name: display name}, e.g. FireDrone
    /// Fleet's `http://fleet:8000/api/drone-names`. The web app then shows
    /// "Dev Drone 1" instead of fd-0003. Fetched at most once a minute.
    #[arg(long, env = "FLIGHT_REVIEW_VEHICLE_NAMES_URL")]
    vehicle_names_url: Option<String>,

    /// Where the AI notes on flights come from: `<this>/<log id>` answers
    /// with the note as JSON or 404, e.g. FireDrone Fleet's
    /// `http://fleet:8000/api/flight-notes`. The log's page then shows it.
    #[arg(long, env = "FLIGHT_REVIEW_NOTES_URL")]
    notes_url: Option<String>,

    /// Serve a read-only MCP endpoint at /mcp, so AI assistants can read
    /// public logs (see `mcp.rs`). It has no sign-in of its own: only behind
    /// a proxy that authenticates every request and sets --mcp-user-header.
    #[arg(long, env = "FLIGHT_REVIEW_MCP")]
    mcp: bool,

    /// The web app's public URL (e.g. `https://logs.example.com`), for links
    /// to the log viewer in MCP answers.
    #[arg(long, env = "FLIGHT_REVIEW_PUBLIC_URL")]
    public_url: Option<String>,

    /// `Host` values the MCP endpoint accepts, comma-separated (e.g.
    /// `logs.example.com`). Required with --mcp.
    #[arg(long, env = "FLIGHT_REVIEW_MCP_ALLOWED_HOSTS", value_delimiter = ',')]
    mcp_allowed_hosts: Vec<String>,

    /// Browser origins the MCP endpoint accepts, comma-separated (e.g.
    /// `https://claude.ai`). Requests without an Origin always pass.
    #[arg(long, env = "FLIGHT_REVIEW_MCP_ALLOWED_ORIGINS", value_delimiter = ',')]
    mcp_allowed_origins: Vec<String>,

    /// Header the authenticating proxy sets to the signed-in person (e.g.
    /// `X-Fleet-User`); MCP requests without it are refused. Only safe if
    /// the proxy also strips it from incoming requests.
    #[arg(long, env = "FLIGHT_REVIEW_MCP_USER_HEADER")]
    mcp_user_header: Option<String>,
}

#[derive(Args)]
struct MigrateConfig {
    /// Path to v1 logs.sqlite database
    #[arg(long)]
    v1_db: String,

    /// v2 database URL
    #[arg(long, default_value = "sqlite:///data/flight-review.db")]
    db: String,
}

#[tokio::main]
async fn main() {
    let cli = Cli::parse();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    match cli.command {
        Command::Serve(config) => run_server(config).await,
        #[cfg(feature = "sqlite")]
        Command::Migrate(config) => run_migrate(config).await,
        #[cfg(not(feature = "sqlite"))]
        Command::Migrate(_) => {
            eprintln!("Error: the 'migrate' command requires the 'sqlite' feature.");
            std::process::exit(1);
        }
    }
}

async fn run_server(config: ServeConfig) {
    tracing::info!(
        "flight-review-server v{} (converter {}, px4-ulog {}, git {}, built {})",
        env!("CARGO_PKG_VERSION"),
        flight_review::VERSION,
        flight_review::PX4_ULOG_VERSION,
        env!("GIT_SHA"),
        env!("BUILD_TIME"),
    );
    tracing::info!("db:      {}", config.db);
    tracing::info!("storage: {}", config.storage);
    tracing::info!("listen:  {}:{}", config.host, config.port);
    if let Some(ref prefix) = config.v1_ulg_prefix {
        tracing::info!("v1 ULG prefix: {}", prefix);
    }
    if config.mapbox_token.is_some() {
        tracing::info!("mapbox geocoding: enabled");
    }
    if let Some(ref h) = config.vehicle_name_header {
        tracing::info!("vehicle name from header: {}", h);
    }

    let db = db::create_db(&config.db)
        .await
        .expect("failed to connect to database");
    let storage = Arc::new(FileStorage::from_url(&config.storage).expect("failed to init storage"));

    let state = Arc::new(AppState {
        db,
        storage,
        v1_ulg_prefix: config.v1_ulg_prefix,
        mapbox_token: config.mapbox_token,
        vehicle_name_header: config.vehicle_name_header,
        http_client: reqwest::Client::new(),
    });

    // FireDrone: flight modes of logs uploaded before log_flight_modes existed
    tokio::spawn(flight_review_server::flight_modes::backfill(
        state.db.clone(),
        state.storage.clone(),
    ));

    if let Some(ref dir) = config.static_dir {
        tracing::info!("frontend: {}", dir.display());
    }
    for link in &config.nav_links {
        tracing::info!("nav link: {} -> {}", link.name, link.url);
    }
    if let Some(ref url) = config.vehicle_names_url {
        tracing::info!("vehicle names: {url}");
    }
    if let Some(ref url) = config.notes_url {
        tracing::info!("flight notes: {url}");
    }
    let notes = Arc::new(webapp::FlightNotes::new(config.notes_url));
    let names = Arc::new(webapp::VehicleNames::new(config.vehicle_names_url));
    let mut app = flight_review_server::build_router(state.clone())
        .merge(webapp::router_with_names(
            config.static_dir.as_deref(),
            config.nav_links,
            names.clone(),
        ))
        .merge(webapp::notes_router(notes));

    // FireDrone: read-only MCP endpoint
    if config.mcp {
        if config.mcp_allowed_hosts.is_empty() {
            eprintln!("Error: --mcp needs --mcp-allowed-hosts (the host name clients use)");
            std::process::exit(2);
        }
        match &config.mcp_user_header {
            Some(h) => tracing::info!("mcp: /mcp, signed-in person from {h}"),
            None => tracing::warn!(
                "mcp: /mcp without --mcp-user-header: anyone who can reach it reads public logs"
            ),
        }
        tracing::info!("mcp: hosts {:?}", config.mcp_allowed_hosts);
        app = app.merge(flight_review_server::mcp::router(
            state,
            names,
            flight_review_server::mcp::McpConfig {
                public_url: config.public_url,
                allowed_hosts: config.mcp_allowed_hosts,
                allowed_origins: config.mcp_allowed_origins,
                user_header: config.mcp_user_header,
            },
        ));
    }

    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr)
        .await
        .expect("failed to bind listener");

    tracing::info!("server listening on {addr}");
    axum::serve(listener, app).await.expect("server error");
}

/// Map v1 MavType string to a normalized vehicle type category.
#[cfg(feature = "sqlite")]
fn map_v1_mav_type(mav_type: &str) -> String {
    match mav_type {
        "Quadrotor" | "Hexarotor" | "Octorotor" | "Coaxial" | "Tricopter" | "Helicopter" => {
            "Multirotor".to_string()
        }
        "Fixed Wing" => "Fixed Wing".to_string(),
        s if s.starts_with("VTOL") => "VTOL".to_string(),
        "Rover" => "Rover".to_string(),
        "Boat" => "Boat".to_string(),
        "Submarine" => "Submarine".to_string(),
        _ => "Other".to_string(),
    }
}

#[cfg(feature = "sqlite")]
async fn run_migrate(config: MigrateConfig) {
    use chrono::{NaiveDateTime, TimeZone, Utc};
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use sqlx::Row;
    use std::str::FromStr;
    use uuid::Uuid;

    tracing::info!("Migrating from v1 database: {}", config.v1_db);
    tracing::info!("Target v2 database: {}", config.db);

    // Open v1 SQLite (read-only)
    let v1_opts = SqliteConnectOptions::from_str(&config.v1_db)
        .expect("invalid v1 database path")
        .read_only(true);
    let v1_pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(v1_opts)
        .await
        .expect("failed to open v1 database");

    // Open v2 DB
    let v2_db = db::create_db(&config.db)
        .await
        .expect("failed to connect to v2 database");

    // Query all v1 rows with LEFT JOIN
    let rows = sqlx::query(
        "SELECT \
            l.Id, l.Date, l.Description, l.OriginalFilename, l.Source, l.Public, l.Token, l.Type, \
            l.WindSpeed, l.Rating, l.Feedback, l.VideoUrl, \
            g.Duration, g.MavType, g.Estimator, g.AutostartId, g.Hardware, g.Software, \
            g.SoftwareVersion, g.NumLoggedErrors, g.NumLoggedWarnings, g.FlightModes, \
            g.FlightModeDurations, g.UUID, g.StartTime \
         FROM Logs l \
         LEFT JOIN LogsGenerated g ON l.Id = g.Id",
    )
    .fetch_all(&v1_pool)
    .await
    .expect("failed to query v1 database");

    let total = rows.len();
    tracing::info!("Found {} records in v1 database", total);

    let mut imported = 0u64;
    let mut skipped = 0u64;

    for (i, row) in rows.iter().enumerate() {
        // Parse UUID
        let id_str: String = row.try_get("Id").unwrap_or_default();
        let id = match Uuid::parse_str(&id_str) {
            Ok(id) => id,
            Err(e) => {
                tracing::warn!("Skipping row with invalid UUID '{}': {}", id_str, e);
                skipped += 1;
                continue;
            }
        };

        // Check if already exists in v2
        match v2_db.get(id).await {
            Ok(Some(_)) => {
                skipped += 1;
                continue;
            }
            Err(e) => {
                tracing::warn!("Error checking for existing record {}: {}", id, e);
                skipped += 1;
                continue;
            }
            Ok(None) => {} // proceed
        }

        // Parse created_at from Logs.Date
        let date_str: String = row.try_get("Date").unwrap_or_default();
        let created_at = chrono::DateTime::parse_from_rfc3339(&date_str)
            .map(|dt| dt.with_timezone(&Utc))
            .or_else(|_| {
                NaiveDateTime::parse_from_str(&date_str, "%Y-%m-%d %H:%M:%S")
                    .map(|ndt| Utc.from_utc_datetime(&ndt))
            })
            .or_else(|_| {
                NaiveDateTime::parse_from_str(&date_str, "%Y-%m-%d")
                    .map(|ndt| Utc.from_utc_datetime(&ndt))
            })
            .unwrap_or_else(|_| Utc::now());

        let filename: String = row
            .try_get("OriginalFilename")
            .unwrap_or_else(|_| format!("{}.ulg", id));

        let is_public: bool = row.try_get::<i32, _>("Public").unwrap_or(0) == 1;

        let delete_token: String = row
            .try_get("Token")
            .unwrap_or_else(|_| Uuid::new_v4().simple().to_string());

        // LogsGenerated fields (all optional since it's a LEFT JOIN)
        let hardware: Option<String> = row.try_get("Hardware").ok().flatten();
        let mav_type: Option<String> = row.try_get("MavType").ok().flatten();
        let software_version: Option<String> = row.try_get("SoftwareVersion").ok().flatten();
        let duration_str: Option<String> = row.try_get("Duration").ok().flatten();

        let sys_name = hardware.clone().or(mav_type);
        let ver_hw = hardware;
        let ver_sw_release_str = software_version;
        let flight_duration_s = duration_str.as_deref().and_then(|s| s.parse::<f64>().ok());

        // Pilot-provided context fields from v1 Logs table
        let description: Option<String> = row.try_get("Description").ok().flatten();
        let source: Option<String> = row.try_get("Source").ok().flatten();
        let wind_speed: Option<String> = row.try_get("WindSpeed").ok().flatten();
        let rating_str: Option<String> = row.try_get("Rating").ok().flatten();
        let rating: Option<i32> = rating_str.as_deref().and_then(|s| s.parse::<i32>().ok());
        let feedback: Option<String> = row.try_get("Feedback").ok().flatten();
        let video_url: Option<String> = row.try_get("VideoUrl").ok().flatten();

        // Search fields from v1 LogsGenerated
        let sys_uuid: Option<String> = row.try_get("UUID").ok().flatten();
        let ver_sw: Option<String> = row.try_get("Software").ok().flatten();
        let v1_mav_type: Option<String> = row.try_get("MavType").ok().flatten();
        let vehicle_type = v1_mav_type.as_deref().map(map_v1_mav_type);
        let num_errors_str: Option<String> = row.try_get("NumLoggedErrors").ok().flatten();
        let error_count: Option<i32> = num_errors_str
            .as_deref()
            .and_then(|s| s.parse::<i32>().ok());
        let num_warnings_str: Option<String> = row.try_get("NumLoggedWarnings").ok().flatten();
        let warning_count: Option<i32> = num_warnings_str
            .as_deref()
            .and_then(|s| s.parse::<i32>().ok());

        let record = db::LogRecord {
            id,
            filename,
            created_at,
            file_size: 0,
            sys_name,
            ver_hw,
            ver_sw_release_str,
            flight_duration_s,
            topic_count: 0,
            lat: None,
            lon: None,
            is_public,
            delete_token,
            description,
            wind_speed,
            rating,
            feedback,
            video_url,
            source,
            pilot_name: None,
            vehicle_name: None,
            tags: None,
            location_name: None,
            mission_type: None,
            sys_uuid,
            ver_sw,
            vehicle_type,
            localization_sources: None,
            vibration_status: None,
            battery_min_voltage: None,
            gps_max_eph: None,
            max_speed_m_s: None,
            total_distance_m: None,
            error_count,
            warning_count,
            analysis_version: None,
            diagnostic_flags: None,
        };

        match v2_db.insert(&record).await {
            Ok(()) => imported += 1,
            Err(e) => {
                tracing::warn!("Failed to insert {}: {}", id, e);
                skipped += 1;
            }
        }

        if (i + 1) % 1000 == 0 {
            tracing::info!(
                "Progress: {}/{} processed ({} imported, {} skipped)",
                i + 1,
                total,
                imported,
                skipped
            );
        }
    }

    tracing::info!(
        "Migration complete: {} imported, {} skipped, {} total in v1",
        imported,
        skipped,
        total
    );
}
