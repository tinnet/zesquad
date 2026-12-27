#!/usr/bin/env bash
# Smoke test for a Linux release binary, run by ci.yml and release.yml on the runner that built it.
#
#   smoke-test.sh <binary> [version]
#
# Run it from the directory with the binary's public/ and resources/views/. Fails unless the
# binary is static, prints `zesquad <version>` as the first line of --version (when a version is
# given), serves /healthz, a page and its stylesheet, and stops when told to.
set -euo pipefail

bin=$1
version=${2:-}

# Static or static-pie: no PT_INTERP, so it runs on distroless/static (no dynamic loader).
headers=$(readelf --program-headers --wide "$bin")
if grep -q INTERP <<<"$headers"; then
  echo "$bin is dynamically linked:" >&2
  grep -A1 INTERP <<<"$headers" >&2
  exit 1
fi

if [ -n "$version" ]; then
  out=$("$bin" --version | head -n1)
  echo "$out"
  [ "$out" = "zesquad $version" ]
fi

# Port 0, then the address it says it bound: the health check reaches this server, no other.
dir=$(mktemp -d)
APP_KEY=$("$bin" key:generate --show)
export APP_KEY APP_URL=http://localhost SERVER_HOST=127.0.0.1 LOG_FORMAT=json
export DATABASE_URL="sqlite://$dir/smoke.db?mode=rwc"
SERVER_PORT=0 "$bin" start >"$dir/log" 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; rm -rf "$dir"' EXIT

fail() {
  echo "$1:" >&2
  cat "$dir/log" >&2
  exit 1
}

# In production only APP_URL's host is answered.
get() { curl -fsS -H "Host: localhost" "http://127.0.0.1:$port$1"; }

tries=100
for _ in $(seq "$tries"); do
  kill -0 "$pid" 2>/dev/null || fail "zesquad start exited"
  port=$(grep -o 'running at `http://127.0.0.1:[0-9]*' "$dir/log" | cut -d: -f3 || true)
  if [ -n "$port" ] && SERVER_PORT=$port "$bin" healthcheck; then
    css=$(get /privacy | grep -o '/css/style.css[^"]*') || fail "no page"
    get "$css" >/dev/null || fail "no $css"
    kill "$pid"
    wait "$pid" || fail "zesquad start didn't stop cleanly"
    exit 0
  fi
  sleep 0.1
done
fail "zesquad not healthy after $tries tries"
