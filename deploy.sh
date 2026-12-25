#!/usr/bin/env bash
# Pasang atau perbarui NMS di Ubuntu, lengkap dengan HTTPS. Aman dijalankan berulang.
#
#   sudo bash deploy.sh            pasang, atau perbarui ke versi terbaru
#   sudo bash deploy.sh backup     cadangkan database ke /opt/nms/backups
#   sudo bash deploy.sh vpn        aktifkan VPN ke jaringan switch, lalu perbarui
#
# NMS berjalan di Docker dan hanya terbuka di 127.0.0.1. Nginx di server ini yang melayani domainnya,
# jadi situs lain di server yang sama tidak terganggu.
set -euo pipefail

DOMAIN=${NMS_DOMAIN:-nms.harco.web.id}
REPO=${NMS_REPO:-https://github.com/harcotech/NMS.git}
DIR=/opt/nms
ACME=/var/www/nms-acme
KEEP_BACKUPS_DAYS=14
BUILDER=nms-build

say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nGAGAL: %s\n' "$*" >&2; exit 1; }

confirm() {
  local answer
  [ -t 0 ] || die "$1 Jalankan lewat terminal supaya bisa dikonfirmasi."
  read -r -p "$1 Lanjutkan? [y/N] " answer
  [[ $answer == [yY] ]] || die "dibatalkan; tidak ada yang diubah pada langkah ini."
}

apt_install() {
  apt-get update -q
  DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends "$@"
}

port_used() { [ -n "$(ss -Hltn "sport = :$1")" ]; }

install_packages() {
  say "Memeriksa paket"
  local missing=()
  command -v git >/dev/null || missing+=(git)
  command -v ss >/dev/null || missing+=(iproute2)
  command -v openssl >/dev/null || missing+=(openssl)
  [ -e /etc/ssl/certs/ca-certificates.crt ] || missing+=(ca-certificates)
  # Certbot bisa saja dipasang lewat snap; jangan pasang yang kedua.
  command -v certbot >/dev/null || missing+=(certbot)
  [ ${#missing[@]} -eq 0 ] || apt_install "${missing[@]}"

  if ! command -v nginx >/dev/null; then
    if port_used 80 || port_used 443; then
      die "port 80 atau 443 dipakai program selain Nginx. Skrip ini hanya mendukung Nginx."
    fi
    apt_install nginx
  fi
  if ! command -v docker >/dev/null; then
    if [ "$(cat /proc/sys/net/ipv4/ip_forward)" = 1 ]; then
      confirm "Server ini meneruskan paket jaringan (router, VPN, atau hypervisor). Docker mengubah aturan firewall FORWARD dan bisa memutus lalu lintas itu."
    fi
    apt_install docker.io docker-compose-v2 docker-buildx
  fi
  if ! docker info >/dev/null 2>&1; then
    systemctl enable --now docker || die "Docker tidak bisa dinyalakan."
    docker info >/dev/null || die "Docker tidak menjawab."
  fi
  docker buildx version >/dev/null 2>&1 ||
    die "plugin Docker Buildx tidak ada. Pasang docker-buildx (paket Ubuntu) atau docker-buildx-plugin (paket Docker)."
  docker compose version >/dev/null 2>&1 ||
    die "plugin Docker Compose tidak ada. Pasang docker-compose-v2 (paket Ubuntu) atau docker-compose-plugin (paket Docker)."
}

check_resources() {
  local memory disk
  memory=$(awk '/MemTotal|SwapTotal/ { sum += $2 } END { print int(sum / 1024) }' /proc/meminfo)
  disk=$(df -Pm /var/lib | awk 'NR == 2 { print $4 }')
  [ "$memory" -ge 1800 ] || die "RAM dan swap hanya $memory MB; build butuh sekitar 2 GB. Tambahkan swap dulu."
  [ "$disk" -ge 8000 ] || die "ruang kosong hanya $disk MB; butuh sekitar 8 GB."
}

# Waktu gangguan di pesan dan masa berlaku login bergantung pada jam server.
check_clock() {
  command -v timedatectl >/dev/null || return 0
  if [ "$(timedatectl show -p NTPSynchronized --value 2>/dev/null)" != yes ]; then
    say "PERINGATAN: jam server belum tersinkron NTP. Aktifkan: timedatectl set-ntp true"
  fi
}

fetch_code() {
  say "Mengambil kode terbaru"
  if [ -d $DIR/.git ]; then
    git -C $DIR pull --ff-only
  else
    [ ! -e $DIR ] || [ -z "$(ls -A $DIR)" ] || die "$DIR sudah ada dan bukan hasil pemasangan NMS."
    git clone "$REPO" $DIR
  fi
}

write_env() {
  [ ! -e .env ] || return 0
  say "Membuat rahasia di $DIR/.env"
  local port
  for port in 18080 18443; do
    ! port_used $port || die "port $port sudah dipakai program lain."
  done
  (
    umask 077
    cat >.env.new <<ENV
# Dibuat oleh deploy.sh. JANGAN HILANG: tanpa SNMP_CRYPTO_KEY, kredensial SNMP di backup tidak bisa dibuka.
POSTGRES_PASSWORD=$(openssl rand -hex 24)
JWT_SECRET=$(openssl rand -hex 32)
SNMP_CRYPTO_KEY=$(openssl rand -base64 32)

# Hanya bisa dicapai dari Nginx di server ini.
HTTP_PORT=127.0.0.1:18080
HTTPS_PORT=127.0.0.1:18443
COMPOSE_FILE=docker-compose.prod.yml:deploy/behind-proxy.yml

# Notifikasi WhatsApp lewat WAHA; kosongkan WA_BASE_URL untuk mematikan.
WA_BASE_URL=
WA_API_KEY=
WA_SESSION=default
WA_GROUP_ID=
WA_MIN_SEVERITY=critical

# Penerima trap dan syslog; lihat Docs/DEPLOYMENT.md. Buka komentar setelah VPN ke jaringan switch siap.
#COMPOSE_PROFILES=collector
#COLLECTOR_LISTEN_IP=
#COLLECTOR_ALLOWED_CIDRS=
# Port UDP publik untuk VPN. Aktifkan VPN dengan: sudo bash deploy.sh vpn
#VPN_PORT=51820
ENV
  )
  mv .env.new .env
}

env_value() { sed -n "s/^$1=//p" .env | tail -n 1; }

set_env() { # nama nilai
  if grep -q "^$1=" .env; then sed -i "s|^$1=.*|$1=$2|" .env; else printf '%s=%s\n' "$1" "$2" >>.env; fi
}

vpn_enabled() { [[ ,$(env_value COMPOSE_PROFILES), == *,vpn,* ]]; }

# Hanya memeriksa server dan mengubah .env; container dijalankan start_stack.
enable_vpn() {
  say "Mengaktifkan VPN"
  local port files profiles name
  port=$(env_value VPN_PORT)
  port=${port:-51820}
  modprobe wireguard || die "kernel server ini tidak punya WireGuard. Butuh Ubuntu 20.04 ke atas dengan kernel bawaan."
  echo wireguard >/etc/modules-load.d/nms-wireguard.conf
  if ! vpn_enabled && [ -n "$(ss -Hlun "sport = :$port")" ]; then
    die "UDP $port sudah dipakai. Bila oleh WireGuard di server ini (wg show), matikan dulu, atau isi VPN_PORT lain di $DIR/.env."
  fi
  files=$(env_value COMPOSE_FILE)
  [ -n "$files" ] || die "COMPOSE_FILE tidak ada di $DIR/.env."
  [[ :$files: == *:deploy/vpn.yml:* ]] || set_env COMPOSE_FILE "$files:deploy/vpn.yml"
  profiles=$(env_value COMPOSE_PROFILES)
  for name in collector vpn; do
    [[ ,$profiles, == *,$name,* ]] || profiles=${profiles:+$profiles,}$name
  done
  set_env COMPOSE_PROFILES "$profiles"
}

# Untuk sambungan dari Nginx server ke container, yang tidak pernah keluar dari server ini.
write_internal_certificate() {
  [ ! -e deploy/certs/fullchain.pem ] || return 0
  install -d -m 750 -g 101 deploy/certs
  openssl req -x509 -newkey rsa:2048 -nodes -days 3650 -subj "/CN=nms-internal" \
    -keyout deploy/certs/privkey.pem -out deploy/certs/fullchain.pem 2>/dev/null
  chgrp 101 deploy/certs/*.pem
  chmod 640 deploy/certs/*.pem
}

# Build berjalan di container terpisah dengan batas RAM dan prioritas CPU rendah. Bila memori kurang, yang
# dihentikan adalah build, bukan aplikasi lain di server ini.
build_images() {
  local available swap limit jobs=1 status=0
  available=$(awk '/MemAvailable/ { print int($2 / 1024) }' /proc/meminfo)
  swap=$(awk '/SwapFree/ { print int($2 / 1024) }' /proc/meminfo)
  limit=$((available - 300))
  # Terukur: build lengkap memakai 900 MB RAM ditambah 185 MB swap dengan satu proses.
  if [ $limit -lt 800 ] || [ $((limit + swap / 2)) -lt 1200 ]; then
    die "memori kosong tidak cukup untuk build (RAM $available MB, swap $swap MB). Tambahkan RAM atau swap."
  fi
  if [ $limit -gt 3000 ]; then limit=3000; fi
  if [ $limit -ge 2000 ]; then jobs=2; fi
  echo "Batas build: RAM $limit MB, swap $((swap / 2)) MB, $jobs proses."

  docker buildx rm --keep-state $BUILDER >/dev/null 2>&1 || true
  docker buildx create --name $BUILDER --driver docker-container --driver-opt \
    "memory=${limit}m,memory-swap=$((limit + swap / 2))m,cpu-shares=128" >/dev/null
  BUILDX_BUILDER=$BUILDER docker compose build --pull --build-arg CARGO_BUILD_JOBS=$jobs || status=$?
  # Cache build tetap disimpan supaya pembaruan berikutnya lebih cepat.
  docker buildx rm --keep-state $BUILDER >/dev/null
  [ $status = 0 ] || die "build gagal. Versi yang sedang berjalan tidak berubah."
}

start_stack() {
  if [ -n "$(docker compose ps -q --status running postgres 2>/dev/null)" ]; then backup; fi
  say "Membangun dan menjalankan NMS (pertama kali bisa 10-30 menit)"
  build_images
  # Perbaikan keamanan PostgreSQL; versi utamanya tetap.
  docker compose pull --ignore-buildable --quiet
  docker compose up -d --wait --remove-orphans
}

reload_nginx() {
  if [ -d /run/systemd/system ]; then systemctl reload-or-restart nginx; else nginx -s reload || nginx; fi
}

# Pasang isi dari stdin sebagai situs NMS; kembalikan yang lama bila Nginx menolaknya.
# Namanya sengaja terakhir menurut abjad: situs pertama di port 443 menjadi tujuan bawaan untuk domain yang
# tidak dikenal, dan itu harus tetap situs yang sudah ada.
install_site() {
  local site=/etc/nginx/sites-enabled/zz-nms.conf old
  old=$(mktemp)
  if [ -e $site ]; then cp $site "$old"; fi
  cat >$site
  if ! nginx -t; then
    if [ -s "$old" ]; then cp "$old" $site; else rm -f $site; fi
    rm -f "$old"
    die "konfigurasi Nginx ditolak dan sudah dikembalikan. Situs lain tidak berubah."
  fi
  rm -f "$old"
  reload_nginx
}

site_http() {
  echo "# Dibuat oleh $DIR/deploy.sh; perubahan manual akan tertimpa."
  # Bawaan Nginx mengikuti CPU dan bisa hanya 32, terlalu kecil untuk nama domain ini. Direktif ini tidak
  # boleh ganda, jadi pengaturan yang sudah ada dibiarkan.
  if ! grep -RhsE --exclude=zz-nms.conf '^[[:space:]]*server_names_hash_bucket_size[[:space:]]' \
    /etc/nginx/nginx.conf /etc/nginx/conf.d /etc/nginx/sites-enabled >/dev/null; then
    echo "server_names_hash_bucket_size 128;"
  fi
  cat <<NGINX
server {
    listen 80;
    server_name $DOMAIN;
    location /.well-known/acme-challenge/ { root $ACME; }
    location / { return 301 https://\$host\$request_uri; }
}
NGINX
}

site_https() {
  site_http
  cat <<NGINX
server {
    listen 443 ssl;
    server_name $DOMAIN;
    ssl_certificate /etc/letsencrypt/live/$DOMAIN/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/$DOMAIN/privkey.pem;
    ssl_protocols TLSv1.2 TLSv1.3;
    client_max_body_size 64k;

    location / {
        proxy_pass https://127.0.0.1:18443;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header Connection "";
    }
    location = /api/v1/ws {
        proxy_pass https://127.0.0.1:18443;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 90s;
        proxy_send_timeout 90s;
    }
}
NGINX
}

setup_https() {
  say "Menyiapkan https://$DOMAIN"
  nginx -t 2>/dev/null || die "konfigurasi Nginx yang sekarang sudah bermasalah. Perbaiki dulu; lihat: nginx -t"
  local other
  other=$(grep -RlsE "server_name[^;]*[[:space:]]${DOMAIN}[[:space:];]" /etc/nginx/sites-enabled /etc/nginx/conf.d |
    grep -v '^/etc/nginx/sites-enabled/zz-nms.conf$' || true)
  [ -z "$other" ] || die "$DOMAIN sudah diatur di: $other. Hapus dulu dari sana."
  install -d $ACME
  if [ ! -e "/etc/letsencrypt/live/$DOMAIN/fullchain.pem" ]; then
    site_http | install_site
    # Certbot meminta email dan persetujuan ketentuan Let's Encrypt bila belum ada akun di server ini.
    certbot certonly --webroot -w $ACME -d "$DOMAIN" --deploy-hook "nginx -s reload" ||
      die "sertifikat gagal dibuat. Pastikan DNS $DOMAIN mengarah ke server ini dan port 80 terbuka, lalu ulangi."
  fi
  site_https | install_site
  local try
  for try in 1 2 3 4 5; do
    if curl -fsS -m 10 -o /dev/null --resolve "$DOMAIN:443:127.0.0.1" "https://$DOMAIN/api/v1/health"; then return 0; fi
    sleep "$try"
  done
  die "https://$DOMAIN tidak menjawab dengan benar."
}

create_admin() {
  local count username email
  count=$(docker compose exec -T postgres psql -qAt -U nms -d nms \
    -c "SELECT count(*) FROM users WHERE role = 'admin' AND is_active")
  [ "$count" = 0 ] || return 0
  say "Membuat akun admin"
  if [ ! -t 0 ]; then
    echo "Tidak ada terminal. Jalankan nanti: cd $DIR && sudo docker compose exec api nms-api create-admin USERNAME EMAIL"
    return 0
  fi
  read -r -p "Username admin: " username
  read -r -p "Email admin: " email
  docker compose exec api nms-api create-admin "$username" "$email" ||
    die "akun admin belum dibuat. Jalankan skrip ini lagi untuk mengulang."
}

backup() {
  say "Mencadangkan database"
  local file
  install -d -m 700 backups
  file=backups/nms-$(date +%Y%m%d-%H%M%S).dump
  if ! (umask 077 && docker compose exec -T postgres pg_dump -U nms -Fc nms >"$file.part"); then
    rm -f "$file.part"
    die "backup gagal."
  fi
  mv "$file.part" "$file"
  find backups -name 'nms-*.dump' -mtime +$KEEP_BACKUPS_DAYS -delete
  echo "$DIR/$file"
}

schedule_backup() {
  echo "30 2 * * * root bash $DIR/deploy.sh backup >/dev/null" >/etc/cron.d/nms-backup
  # Saat server menyala, Docker bisa menjalankan worker sebelum vpn-gateway, dan itu tidak dicobanya lagi.
  if vpn_enabled; then
    echo "@reboot root sleep 60; cd $DIR && docker compose up -d --no-build >/dev/null 2>&1" >/etc/cron.d/nms-start
  else
    rm -f /etc/cron.d/nms-start
  fi
  command -v cron >/dev/null || echo "Peringatan: cron tidak terpasang, jadi backup harian tidak berjalan."
}

main() {
  [ "$(id -u)" = 0 ] || die "jalankan dengan sudo."
  case ${1:-install} in
    backup)
      cd $DIR
      backup
      ;;
    install | vpn)
      command -v apt-get >/dev/null || die "skrip ini untuk Ubuntu atau Debian."
      check_resources
      check_clock
      install_packages
      command -v curl >/dev/null || apt_install curl
      fetch_code
      # Lanjutkan dengan versi skrip yang baru diambil.
      exec bash $DIR/deploy.sh continue "${1:-install}"
      ;;
    continue)
      cd $DIR
      write_env
      if [ "${2:-}" = vpn ]; then enable_vpn; fi
      write_internal_certificate
      start_stack
      setup_https
      schedule_backup
      create_admin
      say "Selesai: https://$DOMAIN"
      if vpn_enabled; then echo "VPN aktif. Buka UDP $(env_value VPN_PORT | grep . || echo 51820) di firewall, lalu atur site di menu VPN / Site."; fi
      echo "Salin $DIR/.env ke tempat aman di luar server ini."
      ;;
    *) die "argumen: (kosong) | backup | vpn" ;;
  esac
}

main "$@"
