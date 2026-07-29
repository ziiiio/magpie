//! Admin tool behind `scripts/rebuild-readmodels.sh`: drop + replay the read
//! models of every budget in the Postgres event log at `DATABASE_URL`.

use magpie_store::rebuild::rebuild_postgres_all;
use magpie_store::PostgresEventLog;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let url = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "postgres://magpie:magpie@localhost:5433/magpie".to_owned());
    let log = match PostgresEventLog::connect(&url).await {
        Ok(log) => log,
        Err(err) => {
            eprintln!("rebuild-readmodels: cannot connect to {url}: {err}");
            std::process::exit(1);
        }
    };
    match rebuild_postgres_all(&log).await {
        Ok(report) => {
            for (budget, err) in &report.failed {
                eprintln!("rebuild-readmodels: skipped budget {budget}: {err}");
            }
            println!(
                "rebuild-readmodels: rebuilt {} budget(s), skipped {}",
                report.rebuilt,
                report.failed.len()
            );
        }
        Err(err) => {
            eprintln!("rebuild-readmodels: {err}");
            std::process::exit(1);
        }
    }
}
