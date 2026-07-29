#!/usr/bin/env bash
# Drop + replay read models for every budget on the dev db (ROADMAP 2.2).
# Prerequisite: docker compose up -d db
set -euo pipefail
cd "$(dirname "$0")/.."

exec cargo run -p magpie-store --bin rebuild-readmodels "$@"
