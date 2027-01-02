#!/usr/bin/env bash
# Uji menyeluruh stack produksi dengan simulator SNMP, memakai proyek dan volume sementara.
# Butuh docker, node 22+, dan openssl. Jalankan dari mana saja: deploy/smoke/run.sh [beban]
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
export COMPOSE_PROFILES=collector COLLECTOR_TRAP_PORT=11162 COLLECTOR_SYSLOG_PORT=15514
export COLLECTOR_ALLOWED_CIDRS=10.0.0.0/8,172.16.0.0/12,192.168.0.0/16
export WA_BASE_URL=http://waha:3000 WA_GROUP_ID=120363000000000000@g.us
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

for service in postgres api worker collector frontend; do
  id=$("${compose[@]}" ps -q "$service")
  uid=$(docker exec "$id" id -u)
  [ "$uid" != 0 ] || { echo "GAGAL $service berjalan sebagai root"; exit 1; }
done
[ -z "$(docker port "$("${compose[@]}" ps -q postgres)")" ]
[ -z "$(docker port "$("${compose[@]}" ps -q api)")" ]
echo "LOLOS non-root; database dan API tidak membuka port"

printf '%s\n' "$ADMIN_PASSWORD" | "${compose[@]}" exec -T api nms-api create-admin smoke smoke@example.com

SWITCH_IP="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$("${compose[@]}" ps -q snmpd)")"
export SWITCH_IP

: >"$work/out"
NODE_EXTRA_CA_CERTS="$(native "$work/tls/fullchain.pem")" node deploy/smoke/smoke.mjs >"$work/out" 2>&1 &
client=$!
until grep -q '^SIAP' "$work/out"; do
  kill -0 "$client" 2>/dev/null || { cat "$work/out"; exit 1; }
  sleep 1
done
grep -vE '^(SIAP|SOKET)' "$work/out"

# Trap SNMPv3 dan syslog dari net-snmp, dikirim ulang karena collector memuat perangkat baru tiap 5 detik.
from_switch() { "${compose[@]}" exec -T snmpd "$@"; }
for try in $(seq 15); do
  from_switch snmptrap -v3 -e 0x80000000050a0b0c0d -l authPriv -u sha256-aes128 -a SHA-256 -A spike-auth-pass \
    -x AES -X spike-priv-pass collector:1162 '' 1.3.6.1.6.3.1.1.5.3 1.3.6.1.2.1.2.2.1.1.1 i 1
  from_switch sh -c "echo '<30>uji syslog' | nc -u -w1 collector 5514" || true
  if grep -q '^LINK down trap' "$work/out"; then break; fi
  [ "$try" -lt 15 ] || { echo "GAGAL trap tidak sampai ke browser"; exit 1; }
done
echo "LOLOS trap SNMPv3 net-snmp sampai ke browser"
sleep 1
[ "$("${compose[@]}" exec -T postgres psql -qAt -U nms -d nms -c "SELECT count(DISTINCT parsed_event_type IS NULL)
  FROM device_logs WHERE device_id IS NOT NULL AND (parsed_event_type = 'link_down' OR message = 'uji syslog')")" = 2 ]
echo "LOLOS trap dan syslog tersimpan atas nama perangkatnya"
for try in $(seq 10); do
  if grep -q '^LOG diterima' "$work/out"; then break; fi
  [ "$try" -lt 10 ] || { echo "GAGAL log baru tidak sampai ke halaman log"; cat "$work/out"; exit 1; }
  from_switch sh -c "echo '<30>uji syslog' | nc -u -w1 collector 5514" || true
  sleep 1
done
echo "LOLOS log baru diberitahukan ke browser dan bisa dicari"

# Kedua ujung jalur: port 1 di tiap switch simulasi. Trap dikirim switch itu sendiri.
port() { # nama-switch 1|2
  "${compose[@]}" exec -T "$1" snmpset -v2c -c ubah 127.0.0.1 1.3.6.1.2.1.2.2.1.8.1 i "$2" >/dev/null
}
trap_from() { # nama-switch 3=linkDown|4=linkUp
  local access=(-v2c -c public)
  [ "$1" != snmpd ] || access=(-v3 -e 0x80000000050a0b0c0d -l authPriv -u sha256-aes128 -a SHA-256 -A spike-auth-pass
    -x AES -X spike-priv-pass)
  "${compose[@]}" exec -T "$1" snmptrap "${access[@]}" collector:1162 '' "1.3.6.1.6.3.1.1.5.$2" 1.3.6.1.2.1.2.2.1.1.1 i 1
}
messages() { "${compose[@]}" logs --no-log-prefix waha 2>/dev/null | grep '^PESAN' || true; }
link_to() { # down|up: ubah kedua port, lapor lewat trap, tunggu browser dan WhatsApp
  local state=2 kind=3 mark=DOWN seen before try
  if [ "$1" = up ]; then state=1 kind=4 mark=UP; fi
  seen=$(grep -c "^JALUR $1" "$work/out" || true)
  before=$(messages | grep -cF "[$mark] Jalur POP Pamah -> POP Mahadir" || true)
  port snmpd $state; port snmpd2 $state
  trap_from snmpd $kind; trap_from snmpd2 $kind
  for try in $(seq 40); do
    if [ "$(grep -c "^JALUR $1" "$work/out" || true)" -gt "$seen" ] &&
      [ "$(messages | grep -cF "[$mark] Jalur POP Pamah -> POP Mahadir" || true)" -gt "$before" ]; then return 0; fi
    sleep 0.5
  done
  echo "GAGAL jalur $1 tidak sampai ke browser dan WhatsApp"; grep '^JALUR' "$work/out"; messages; exit 1
}
link_to down
echo "LOLOS dua switch putus: trap, verifikasi, browser, dan WhatsApp"
for try in $(seq 20); do
  rings=$("${compose[@]}" logs --no-log-prefix waha 2>/dev/null | grep '^SIRINE' || true)
  if [ -n "$rings" ]; then break; fi
  sleep 0.5
done
[ "$rings" = 'SIRINE 20' ] || { echo "GAGAL sirine: '$rings'"; exit 1; }
echo "LOLOS sirine berbunyi sekali untuk jalur putus"
link_to up
echo "LOLOS dua switch tersambung lagi: browser dan WhatsApp"

# Database mati selagi log dan gangguan berdatangan.
"${compose[@]}" stop -t 30 postgres >/dev/null 2>&1
from_switch sh -c 'for n in $(seq 20); do echo "<30>saat database mati $n" | nc -u -w1 collector 5514 & done; wait'
port snmpd 2; port snmpd2 2
sleep 8
[ "$(curl -sk -o /dev/null -w '%{http_code}' "$BASE/api/v1/health")" = 503 ]
"${compose[@]}" start postgres >/dev/null 2>&1
for try in $(seq 60); do
  stored=$("${compose[@]}" exec -T postgres psql -qAt -U nms -d nms \
    -c "SELECT count(*) FROM device_logs WHERE message LIKE 'saat database mati%'" 2>/dev/null || echo 0)
  if [ "$stored" = 20 ] && [ "$(messages | grep -cF '[DOWN] Jalur POP Pamah -> POP Mahadir')" -ge 2 ]; then break; fi
  [ "$try" -lt 60 ] || { echo "GAGAL pulih setelah database mati: $stored dari 20 log"; messages; exit 1; }
  sleep 1
done
echo "LOLOS database mati lalu hidup: 20 log utuh dan jalur putus tetap dikabarkan"
for try in $(seq 60); do
  if [ "$(grep '^SOKET' "$work/out" | tail -n 1)" = 'SOKET tersambung' ]; then break; fi
  [ "$try" -lt 60 ] || { echo "GAGAL WebSocket tidak tersambung lagi"; exit 1; }
  sleep 1
done
link_to up

# Layanan: switch kedua dimatikan sebentar, jadi ping ke sana gagal.
service() { # down|up: tunggu pesan WhatsApp-nya
  local mark=DOWN try
  if [ "$1" = up ]; then mark=UP; fi
  for try in $(seq 60); do
    if [ "$(messages | grep -cF "[$mark] Ping Simulator 2" || true)" -gt 0 ]; then return 0; fi
    sleep 1
  done
  echo "GAGAL layanan $1 tidak sampai ke WhatsApp"; messages; exit 1
}
"${compose[@]}" stop -t 2 snmpd2 >/dev/null 2>&1
service down
"${compose[@]}" start snmpd2 >/dev/null 2>&1
service up
echo "LOLOS layanan mati lalu hidup: ping dan WhatsApp"

# Worker mencatat jumlah trafik sekali per menit.
for try in $(seq 130); do
  if grep -q '^DASHBOARD diterima' "$work/out"; then break; fi
  [ "$try" -lt 130 ] || { echo "GAGAL trafik total atau riwayat jalur tidak sampai ke browser"; cat "$work/out"; exit 1; }
  sleep 1
done
echo "LOLOS trafik total dan riwayat jalur sampai ke browser"

if [ "${1:-}" = beban ]; then . deploy/smoke/load.sh; fi

# Cadangkan lalu pulihkan ke database lain, dan bandingkan isinya.
psql() { "${compose[@]}" exec -T postgres psql -qAt -U nms "$@"; }
count="SELECT (SELECT count(*) FROM devices), (SELECT count(*) FROM users), (SELECT count(*) FROM alert_rules)"
"${compose[@]}" exec -T postgres pg_dump -U nms -Fc nms >"$work/nms.dump"
psql -d postgres -c "CREATE DATABASE pulih"
"${compose[@]}" exec -T postgres pg_restore -U nms -d pulih --exit-on-error <"$work/nms.dump"
[ "$(psql -d nms -c "$count")" = "$(psql -d pulih -c "$count")" ]
echo "LOLOS backup dan restore ($(psql -d pulih -c "$count"))"

# SIGTERM saat polling berjalan dan WebSocket terbuka.
for service in collector worker api; do
  id=$("${compose[@]}" ps -q "$service")
  start=$(date +%s)
  "${compose[@]}" stop -t 20 "$service" >/dev/null 2>&1
  code=$(docker inspect -f '{{.State.ExitCode}}' "$id")
  [ "$code" = 0 ] || { echo "GAGAL $service berhenti dengan kode $code"; exit 1; }
  echo "LOLOS $service berhenti bersih dalam $(($(date +%s) - start)) detik"
done

# Lewat berkas: dengan pipefail, `grep -q` yang berhenti di temuan pertama membuat pipa dianggap gagal.
"${compose[@]}" logs >"$work/logs" 2>&1
[ -s "$work/logs" ] || { echo "GAGAL log kosong"; exit 1; }
if grep -qF -e "$POSTGRES_PASSWORD" -e "$JWT_SECRET" -e "$SNMP_CRYPTO_KEY" \
  -e "$ADMIN_PASSWORD" -e spike-auth-pass -e spike-priv-pass "$work/logs"; then
  echo "GAGAL rahasia muncul di log"; exit 1
fi
echo "LOLOS tidak ada rahasia di log"
echo "SEMUA LOLOS"
