#!/usr/bin/env bash
# Uji menyeluruh stack produksi dengan simulator SNMP, memakai proyek dan volume sementara.
# Butuh docker, node 22+, dan openssl. Jalankan dari mana saja: deploy/smoke/run.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
# Git Bash mengubah path di argumen; container harus menerimanya apa adanya.
export MSYS_NO_PATHCONV=1

work=$(mktemp -d)
native() { if command -v cygpath >/dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
random() { openssl rand -hex 24; }

export POSTGRES_PASSWORD=$(random) JWT_SECRET=$(random) SNMP_CRYPTO_KEY=$(openssl rand -base64 32)
export ACME_DIR=$(native "$work/acme") HTTP_PORT=18080 HTTPS_PORT=18443 TLS_DIR=$(native "$work/tls")
export SNMP_TIMEOUT_MS=1000 SNMP_MAX_RETRIES=0
export ADMIN_PASSWORD=$(random) BASE=https://localhost:18443
: >"$work/empty.env"; empty=$(native "$work/empty.env")
compose=(docker compose --env-file "$empty" -p nms-smoke -f docker-compose.prod.yml -f deploy/smoke/compose.yml)

client=
cleanup() {
  status=$?
  [ -n "$client" ] && kill "$client" 2>/dev/null || true
  [ $status -eq 0 ] || "${compose[@]}" logs --tail 40 || true
  "${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  rm -rf "$work"
  exit $status
}
trap cleanup EXIT

mkdir "$work/tls" "$work/acme"
(cd "$work/tls" && openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost" -keyout privkey.pem -out fullchain.pem 2>/dev/null)
chmod 755 "$work" "$work/tls" "$work/acme"
chmod 644 "$work"/tls/*.pem

"${compose[@]}" config --quiet && echo "LOLOS konfigurasi compose"
"${compose[@]}" up -d --build --wait --quiet-pull
echo "LOLOS semua container sehat"

for service in postgres api worker frontend; do
  id=$("${compose[@]}" ps -q "$service")
  uid=$(docker exec "$id" id -u)
  [ "$uid" != 0 ] || { echo "GAGAL $service berjalan sebagai root"; exit 1; }
done
[ -z "$(docker port "$("${compose[@]}" ps -q postgres)")" ]
[ -z "$(docker port "$("${compose[@]}" ps -q api)")" ]
echo "LOLOS non-root; database dan API tidak membuka port"

printf '%s\n' "$ADMIN_PASSWORD" | "${compose[@]}" exec -T api nms-api create-admin smoke smoke@example.com

NODE_EXTRA_CA_CERTS="$(native "$work/tls/fullchain.pem")" node deploy/smoke/smoke.mjs >"$work/out" 2>&1 &
client=$!
until grep -q '^SIAP' "$work/out"; do
  kill -0 "$client" 2>/dev/null || { cat "$work/out"; exit 1; }
  sleep 1
done
grep -v '^SIAP' "$work/out"

# Cadangkan lalu pulihkan ke database lain, dan bandingkan isinya.
psql() { "${compose[@]}" exec -T postgres psql -qAt -U nms "$@"; }
count="SELECT (SELECT count(*) FROM devices), (SELECT count(*) FROM users), (SELECT count(*) FROM alert_rules)"
"${compose[@]}" exec -T postgres pg_dump -U nms -Fc nms >"$work/nms.dump"
psql -d postgres -c "CREATE DATABASE pulih"
"${compose[@]}" exec -T postgres pg_restore -U nms -d pulih --exit-on-error <"$work/nms.dump"
[ "$(psql -d nms -c "$count")" = "$(psql -d pulih -c "$count")" ]
echo "LOLOS backup dan restore ($(psql -d pulih -c "$count"))"

# SIGTERM saat polling berjalan dan WebSocket terbuka.
for service in worker api; do
  id=$("${compose[@]}" ps -q "$service")
  start=$(date +%s)
  "${compose[@]}" stop -t 20 "$service" >/dev/null 2>&1
  code=$(docker inspect -f '{{.State.ExitCode}}' "$id")
  [ "$code" = 0 ] || { echo "GAGAL $service berhenti dengan kode $code"; exit 1; }
  echo "LOLOS $service berhenti bersih dalam $(($(date +%s) - start)) detik"
done

if "${compose[@]}" logs 2>&1 | grep -qF -e "$POSTGRES_PASSWORD" -e "$JWT_SECRET" -e "$SNMP_CRYPTO_KEY" \
  -e "$ADMIN_PASSWORD" -e spike-auth-pass -e spike-priv-pass; then
  echo "GAGAL rahasia muncul di log"; exit 1
fi
echo "LOLOS tidak ada rahasia di log"
echo "SEMUA LOLOS"
