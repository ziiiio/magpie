//! Binary wrapper around the server library (`scripts/dev-server.sh`).

use magpie_server::{router, AppState};
use magpie_store::PostgresEventLog;

#[tokio::main]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned());
    let token = match std::env::var("MAGPIE_TOKEN") {
        Ok(token) if !token.is_empty() => token,
        _ => {
            eprintln!("magpie-server: set MAGPIE_TOKEN (the bearer token clients present)");
            std::process::exit(1);
        }
    };
    let bind = std::env::var("MAGPIE_BIND").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());

    let log = match PostgresEventLog::connect(&url).await {
        Ok(log) => log,
        Err(err) => {
            eprintln!("magpie-server: cannot connect to {url}: {err}");
            std::process::exit(1);
        }
    };
    let app = router(AppState { log, token });
    let listener = match tokio::net::TcpListener::bind(&bind).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("magpie-server: cannot bind {bind}: {err}");
            std::process::exit(1);
        }
    };
    println!("magpie-server listening on {bind}");
    if let Err(err) = axum::serve(listener, app).await {
        eprintln!("magpie-server: {err}");
        std::process::exit(1);
    }
}
