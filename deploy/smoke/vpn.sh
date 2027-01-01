#!/usr/bin/env bash
# Uji VPN dengan tunnel WireGuard sungguhan ke site tiruan, memakai proyek dan volume sementara.
# Butuh docker, node 22+, curl, dan openssl: deploy/smoke/vpn.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
export MSYS_NO_PATHCONV=1

work=$(mktemp -d)
native() { if command -v cygpath >/dev/null; then cygpath -m "$1"; else echo "$1"; fi; }
random() { openssl rand -hex 24; }
export POSTGRES_PASSWORD=$(random) JWT_SECRET=$(random) SNMP_CRYPTO_KEY=$(openssl rand -base64 32)
export ACME_DIR=$(native "$work/acme") TLS_DIR=$(native "$work/tls")
export HTTP_PORT=127.0.0.1:18081 HTTPS_PORT=127.0.0.1:18444 VPN_PORT=${VPN_PORT:-51821}
export COMPOSE_PROFILES=collector,vpn ADMIN_PASSWORD=$(random)
base=https://localhost:18444/api/v1
: >"$work/empty.env"
compose=(docker compose --env-file "$(native "$work/empty.env")" -p nms-vpn-smoke -f docker-compose.prod.yml
  -f deploy/vpn.yml -f deploy/smoke/vpn-compose.yml)

cleanup() {
  status=$?
  [ $status -eq 0 ] || "${compose[@]}" logs --tail 25 vpn-gateway worker collector api || true
  "${compose[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  rm -rf "$work"
  exit $status
}
trap cleanup EXIT
fail() { echo "GAGAL $*"; exit 1; }
id() { "${compose[@]}" ps -q "$1"; }
sql() { "${compose[@]}" exec -T postgres psql -qAt -U nms -d nms -c "$1"; }
field() { node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const v=process.argv[1].split(".").reduce((o,k)=>o?.[k],JSON.parse(s));process.stdout.write(String(v))})' "$1"; }
call() { # metode path [isi]
  curl -sk --max-time 25 -X "$1" "$base$2" -H "Authorization: Bearer ${token:-}" -H 'Content-Type: application/json' ${3:+-d "$3"}
}
wait_for() { # detik keterangan perintah...
  local limit=$1 label=$2 start=$SECONDS; shift 2
  until "$@"; do
    [ $((SECONDS - start)) -lt "$limit" ] || fail "$label"
    sleep 1
  done
  echo "LOLOS $label ($((SECONDS - start)) detik)"
}

mkdir "$work/tls" "$work/acme"
(cd "$work/tls" && openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=localhost" \
  -keyout privkey.pem -out fullchain.pem 2>/dev/null)
chmod 755 "$work" "$work/tls" "$work/acme"; chmod 644 "$work"/tls/*.pem
"${compose[@]}" up -d --build --wait --quiet-pull
echo "LOLOS semua container sehat"

for service in api frontend worker collector postgres vpn-gateway; do
  caps=$(docker inspect -f '{{.HostConfig.CapAdd}} {{.HostConfig.CapDrop}} {{.HostConfig.ReadonlyRootfs}} {{.HostConfig.Privileged}}' "$(id $service)")
  want='[] [ALL] true false'
  [ $service != vpn-gateway ] || want='[CAP_NET_ADMIN] [ALL] true false'
  [ "$caps" = "$want" ] || fail "hak $service: $caps"
  uid=$(docker exec "$(id $service)" id -u)
  [ $service = vpn-gateway ] || [ "$uid" != 0 ] || fail "$service berjalan sebagai root"
done
! docker exec "$(id worker)" ip link del wg0 2>/dev/null || fail "worker bisa mengubah jaringan"
[ "$(docker port "$(id vpn-gateway)" | cut -d' ' -f1 | sort -u)" = "$VPN_PORT/udp" ] || fail "port gateway"
echo "LOLOS NET_ADMIN hanya di vpn-gateway, dan hanya UDP VPN yang terbuka"

printf '%s\n' "$ADMIN_PASSWORD" | "${compose[@]}" exec -T api nms-api create-admin smoke smoke@example.com >/dev/null
token=$(call POST /auth/login "{\"username\":\"smoke\",\"password\":\"$ADMIN_PASSWORD\"}" | field access_token)
call PATCH /vpn/server '{"endpoint_host":"vpn-gateway"}' >/dev/null
network=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}/{{.IPPrefixLen}} {{end}}' "$(id vpn-gateway)" |
  cut -d' ' -f1 | sed -E 's|^([0-9]+\.[0-9]+)\..*/16$|\1.0.0/16|')
[ "$(call POST /vpn/peers "{\"name\":\"Bentrok\",\"allowed_subnets\":[\"$network\"]}" | field error.code)" = validation ] ||
  fail "jaringan Docker $network diterima sebagai site"
peer=$(call POST /vpn/peers '{"name":"POP Uji","allowed_subnets":["192.168.77.0/24"]}' | field id)

# Config persis dari API. PostUp dilewati karena container menolak sysctl; nilainya diatur Compose.
call GET "/vpn/peers/$peer/config?format=wg" | field content >"$work/site.conf"
grep -E '^(PrivateKey|PresharedKey) = ' "$work/site.conf" | sed 's/.* = //' >"$work/keys"
[ "$(wc -l <"$work/keys")" -ge 1 ] || fail "config tanpa kunci"
grep -v '^PostUp' "$work/site.conf" | "${compose[@]}" exec -T site-router sh -c \
  'umask 077; mkdir -p /etc/wireguard; cat >/etc/wireguard/wg-nms.conf; wg-quick up wg-nms' >/dev/null 2>&1 ||
  fail "wg-quick menolak config"
"${compose[@]}" exec -T -u 0 site-switch ip route add 10.99.10.0/24 via 192.168.77.2

connected() { [ "$(call GET /vpn/peers | field items.0.connected)" = true ]; }
wait_for 40 "site tersambung dengan config dari API" connected
[ "$(call GET /vpn/peers | field items.0.has_private_key)" = false ] || fail "kunci privat site masih disimpan"
echo "LOLOS kunci privat site dihapus setelah tersambung"

device=$(call POST /devices '{"name":"sw-uji","hostname_or_ip":"192.168.77.10","poll_interval_sec":10,"snmp":{"version":"v2c","community":"public"}}' | field id)
[ "$device" != undefined ] || fail "perangkat tidak dibuat"
result=$(call POST "/devices/$device/test-snmp")
[ "$(echo "$result" | field success)" = true ] || fail "Uji SNMP lewat VPN: $result"
echo "LOLOS Uji SNMP dari web sampai ke switch di balik VPN"
up() { [ "$(call GET "/devices/$device" | field status)" = up ]; }
wait_for 40 "polling worker lewat VPN" up

# Ping dikirim worker tanpa hak khusus, dari jaringan milik gateway.
service=$(call POST /services '{"name":"Ping switch","kind":"ping","target":"192.168.77.10","interval_sec":20,"timeout_sec":5}' | field id)
answered() { [ "$(call GET "/services/$service" | field status)" = up ]; }
wait_for 30 "ping ke switch di balik VPN" answered

# Login SSH ke switch: dari web, lewat worker dan tunnel. Password hanya uji, dan tidak boleh muncul di log.
ssh_login() { call PUT "/devices/$device/port-control/login" "{\"username\":\"nms\",\"password\":\"$1\"}"; }
result=$(ssh_login salah-sekali)
[[ $(echo "$result" | field login.test_error) == *ditolak* ]] || fail "password SSH salah: $result"
result=$(ssh_login uji-smoke-ssh)
[ "$(echo "$result" | field login.verified) $(echo "$result" | field login.test_error)" = "true null" ] || fail "login SSH: $result"
"${compose[@]}" exec -T site-switch grep -q 'scheduler add name="nms-uji"' /tmp/ssh.log || fail "perintah SSH tidak sampai"
"${compose[@]}" exec -T site-switch sh -c 'rm /etc/ssh/ssh_host_*; ssh-keygen -A >/dev/null; kill $(cat /run/sshd.pid); sleep 1; /usr/sbin/sshd'
result=$(call POST "/devices/$device/port-control/login/test")
[[ $(echo "$result" | field login.test_error) == *berubah* ]] || fail "kunci SSH yang berubah diterima: $result"
[ -z "$("${compose[@]}" exec -T worker sh -c 'ls /tmp | grep ssh' || true)" ] || fail "berkas SSH tertinggal di worker"
echo "LOLOS login SSH ke switch di balik VPN, dan kunci yang berubah ditolak"

send() {
  "${compose[@]}" exec -T site-switch snmptrap -v2c -c public 10.99.10.1:162 '' \
    1.3.6.1.6.3.1.1.5.3 1.3.6.1.2.1.2.2.1.1.1 i 1
  "${compose[@]}" exec -T site-switch sh -c "echo '<30>$1' | nc -u -w1 10.99.10.1 514" || true
}
stored() { # teks
  send "$1"
  [ "$(sql "SELECT count(DISTINCT app_name IS NOT DISTINCT FROM 'snmptrap') FROM device_logs
    WHERE device_id = '$device' AND host(source_ip) = '192.168.77.10'
      AND (message = '$1' OR app_name = 'snmptrap') AND received_at > now() - interval '15 seconds'")" = 2 ]
}
wait_for 30 "trap dan syslog tiba dengan IP asli switch" stored sebelum

# Site nakal: arahkan seluruh jaringan Docker ke tunnel, lalu coba database dan internet.
database=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$(id postgres)")
public_key=$(call GET /vpn/server | field public_key)
"${compose[@]}" exec -T site-router sh -c "wg set wg-nms peer '$public_key' allowed-ips 0.0.0.0/0 &&
  ip route add $database/32 dev wg-nms && ip route add 1.1.1.1/32 dev wg-nms"
reach() { "${compose[@]}" exec -T site-router timeout 4 bash -c "</dev/tcp/$1/$2" 2>/dev/null; }
! reach "$database" 5432 || fail "site bisa mencapai database"
! reach 1.1.1.1 443 || fail "site bisa memakai internet server"
! reach 10.99.10.1 5432 || fail "port lain terbuka untuk site"
reach 10.99.10.1 514 || fail "syslog TCP tertutup"
echo "LOLOS site hanya bisa mencapai trap dan syslog"

# Gateway berhenti sendiri: container yang menumpang harus pulih tanpa bantuan.
"${compose[@]}" exec -T vpn-gateway kill 1
sleep 3
recovered() { stored sesudah && [ "$(docker inspect -f '{{.State.Health.Status}}' "$(id worker)")" = healthy ] &&
  [ "$(call POST "/devices/$device/test-snmp" | field success)" = true ]; }
wait_for 60 "worker dan collector pulih setelah gateway mulai ulang" recovered

call PATCH "/vpn/peers/$peer" '{"enabled":false}' >/dev/null
removed() { [[ $(docker exec "$(id vpn-gateway)" ip route) != *192.168.77.0* ]]; }
wait_for 10 "site yang dinonaktifkan langsung dilepas" removed
[ "$(sql "SELECT status FROM system_heartbeats WHERE component = 'vpn_gateway'")" = ok ] || fail "heartbeat gateway"

"${compose[@]}" logs >"$work/logs" 2>&1
grep -q 'config VPN berisi kunci diambil' "$work/logs" || fail "export config tidak tercatat"
if grep -qF -f "$work/keys" "$work/logs"; then fail "kunci VPN muncul di log"; fi
if grep -qE 'uji-smoke-ssh|salah-sekali' "$work/logs"; then fail "password SSH muncul di log"; fi
echo "LOLOS export tercatat, dan tidak ada kunci di log"
echo "SEMUA LOLOS"
