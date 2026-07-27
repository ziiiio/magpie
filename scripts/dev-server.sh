#!/usr/bin/env bash
# Run magpie-server against the local dev Postgres.
# Prerequisite: docker compose up -d db
set -euo pipefail
cd "$(dirname "$0")/.."

if ! docker compose ps --status running db 2>/dev/null | grep -q db; then
    echo "dev-server: Postgres is not running; start it with: docker compose up -d db" >&2
    exit 1
fi

exec cargo run -p magpie-server "$@"
