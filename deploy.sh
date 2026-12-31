#!/usr/bin/env bash
# Pasang atau perbarui NMS di Ubuntu, lengkap dengan HTTPS. Aman dijalankan berulang.
#
#   sudo bash deploy.sh            pasang, atau perbarui ke versi terbaru
#   sudo bash deploy.sh backup     cadangkan database ke /opt/nms/backups
#   sudo bash deploy.sh vpn        aktifkan VPN ke jaringan switch, lalu perbarui
#   sudo bash deploy.sh offsite "KUNCI"   izinkan server lain mengambil backup terenkripsi (deploy/watchdog.sh)
#   sudo bash deploy.sh restore PAKET     pulihkan dari backup terenkripsi, juga di server yang masih kosong
#
# Setelah terpasang, pembaruan bisa dijalankan admin dari menu Pembaruan di web. Web hanya menaruh berkas
# permintaan; systemd di server ini yang menjalankan skrip ini (perintah internal: request, check).
#
# NMS berjalan di Docker dan hanya terbuka di 127.0.0.1. Nginx di server ini yang melayani domainnya,
# jadi situs lain di server yang sama tidak terganggu.
set -euo pipefail

DOMAIN=${NMS_DOMAIN:-nms.harco.web.id}
REPO=${NMS_REPO:-https://github.com/harcotech/NMS.git}
# Dirakit GitHub di setiap push (.github/workflows/images.yml), dengan tag COMMIT-NAMA.
IMAGES=${NMS_IMAGES:-ghcr.io/harcotech/nms}
# Setelah selama ini, hasil rakitan GitHub dianggap tidak akan ada dan server merakit sendiri.
IMAGES_WAIT_MINUTES=60
DIR=/opt/nms
ACME=/var/www/nms-acme
KEEP_BACKUPS_DAYS=14
# Di atas ini backup tertua dihapus lebih awal, tetapi tiga terbaru selalu disimpan.
KEEP_BACKUPS_MB=3000
BUILDER=nms-build
# Cukup untuk satu build lengkap, supaya pembaruan berikutnya tetap cepat.
KEEP_CACHE_MB=6000
# request/ bisa ditulis container api, jadi isinya tidak pernah dibaca. status/ hanya bisa ditulis root.
UPDATE=$DIR/deploy/update
LOCK=/run/nms-deploy.lock
# Dibaca pengguna nms-backup, yang hanya bisa mengirim paket terbaru (deploy/offsite-send.sh).
OFFSITE=/var/lib/nms-offsite
PASSPHRASE=/etc/nms-offsite.key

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

# Disk server dipakai bersama aplikasi lain, jadi yang dihapus hanya milik NMS: image lama dikenali dari label
# proyeknya, cache dari builder-nya sendiri.
clean_images() {
  docker image prune -f --filter label=com.docker.compose.project=nms-prod >/dev/null ||
    echo "Peringatan: image NMS yang lama gagal dihapus."
}

trim_build_cache() {
  local flag=--max-used-space
  # Nama pilihan ini di Buildx lama.
  [[ $(docker buildx prune --help) == *$flag* ]] || flag=--keep-storage
  docker buildx prune --builder $BUILDER -f $flag ${KEEP_CACHE_MB}MB >/dev/null ||
    echo "Peringatan: cache build gagal dipangkas."
}

drop_build_cache() {
  docker buildx rm $BUILDER >/dev/null 2>&1 || true
  docker volume rm -f buildx_buildkit_${BUILDER}0_state >/dev/null 2>&1 || true
}

free_disk() { df -Pm /var/lib | awk 'NR == 2 { print $4 }'; }

check_resources() {
  local memory disk
  memory=$(awk '/MemTotal|SwapTotal/ { sum += $2 } END { print int(sum / 1024) }' /proc/meminfo)
  disk=$(free_disk)
  if [ "$disk" -lt 8000 ] && command -v docker >/dev/null; then
    say "Ruang kosong tinggal $disk MB; menghapus sisa pembaruan NMS sebelumnya"
    clean_images
    drop_build_cache
    disk=$(free_disk)
  fi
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
    git -C $DIR fetch -q origin
    git -C $DIR merge --ff-only "$(installable "$(git -C $DIR rev-parse HEAD)")"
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

# publish.sh mengirim image frontend paling akhir, jadi keberadaannya berarti semua image commit itu siap.
images_ready() { # commit
  # GitHub hanya merakit untuk x86_64.
  [ "$(uname -m)" = x86_64 ] && timeout 30 docker buildx imagetools inspect "$IMAGES:$1-frontend" >/dev/null 2>&1
}

# Commit terbaru di GitHub yang bisa dipasang; bila tidak ada yang lebih baru, commit yang diberikan. Commit yang
# masih dirakit GitHub dilewati, kecuali sudah terlalu lama.
installable() { # commit
  local commit newest age
  newest=$(git -C $DIR rev-parse origin/HEAD)
  for commit in $(git -C $DIR rev-list -n 10 "$1..$newest"); do
    age=$((($(date +%s) - $(git -C $DIR log -n 1 --format=%ct "$commit")) / 60))
    if images_ready "$commit" || { [ "$commit" = "$newest" ] && [ $age -ge $IMAGES_WAIT_MINUTES ]; }; then
      echo "$commit"
      return 0
    fi
  done
  echo "$1"
}

# Unduh semuanya dulu, baru ganti nama yang dipakai Compose, jadi unduhan yang gagal tidak mengubah apa pun.
pull_images() { # commit
  local names name
  names=$(docker compose config --images | sed -n 's/^nms-//p' | sort -u)
  [ -n "$names" ] || die "daftar image NMS tidak terbaca dari Compose."
  for name in $names; do
    docker pull -q "$IMAGES:$1-$name" ||
      die "image $name gagal diunduh. Versi yang sedang berjalan tidak berubah; coba lagi nanti."
  done
  for name in $names; do
    docker tag "$IMAGES:$1-$name" "nms-$name"
    docker image rm "$IMAGES:$1-$name" >/dev/null
  done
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
  trim_build_cache
  # Cache build tetap disimpan supaya pembaruan berikutnya lebih cepat.
  docker buildx rm --keep-state $BUILDER >/dev/null
  [ $status = 0 ] || die "build gagal. Versi yang sedang berjalan tidak berubah."
}

start_stack() {
  local database commit old_image=
  database=$(docker compose ps -q --status running postgres 2>/dev/null || true)
  if [ -n "$database" ]; then
    old_image=$(docker inspect -f '{{.Image}}' "$database")
    backup
  fi
  commit=$(git rev-parse HEAD)
  if images_ready "$commit"; then
    say "Mengunduh dan menjalankan NMS"
    pull_images "$commit"
    # Sisa dari saat server masih merakit sendiri; bisa beberapa GB.
    drop_build_cache
  else
    say "Merakit dan menjalankan NMS di server ini (bisa 30 menit atau lebih)"
    echo "Hasil rakitan GitHub tidak bisa diunduh: belum selesai, gagal, atau paketnya belum publik."
    build_images
  fi
  # Perbaikan keamanan PostgreSQL; versi utamanya tetap.
  docker compose pull --ignore-buildable --quiet
  docker compose up -d --wait --remove-orphans
  clean_images
  # Image PostgreSQL tidak berlabel NMS. Yang masih bernama atau dipakai container lain tidak dihapus.
  if [ -n "$old_image" ] && [ "$(docker image inspect -f '{{len .RepoTags}}' "$old_image" 2>/dev/null)" = 0 ]; then
    docker image rm "$old_image" >/dev/null 2>&1 || true
  fi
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

# Dibaca worker, yang memperingatkan bila backup gagal atau tidak berjalan. Waktunya selalu backup terakhir yang
# berhasil; 'epoch' berarti belum pernah.
record_backup() { # ok | down
  local sql="INSERT INTO system_heartbeats (component, status, last_heartbeat_at) VALUES ('backup', 'down', 'epoch')
    ON CONFLICT (component) DO UPDATE SET status = 'down'"
  if [ "$1" = ok ]; then
    sql="INSERT INTO system_heartbeats (component, status) VALUES ('backup', 'ok')
      ON CONFLICT (component) DO UPDATE SET status = 'ok', last_heartbeat_at = now()"
  fi
  docker compose exec -T postgres psql -qX -v ON_ERROR_STOP=1 -U nms -d nms -c "$sql" ||
    echo "Peringatan: hasil backup tidak bisa dicatat di database." >&2
}

# Direktori sendiri, supaya kunci gpg milik server ini tidak tersentuh.
run_gpg() { # berkas-kata-sandi argumen...
  local home status=0
  home=$(mktemp -d)
  gpg --homedir "$home" --batch --quiet --no-tty --pinentry-mode loopback --passphrase-file "$1" "${@:2}" || status=$?
  gpgconf --homedir "$home" --kill gpg-agent >/dev/null 2>&1 || true
  rm -rf "$home"
  return $status
}

# Backup dan .env dalam satu berkas terenkripsi untuk server lain. Kegagalan di sini tidak membatalkan backup atau
# pembaruan; penjaga mengabari grup bila paket baru tidak kunjung ada.
package_offsite() { # dump
  [ -s $PASSPHRASE ] || return 0
  local name=${1##*/} packages=$OFFSITE/packages part
  name=${name%.dump}.gpg
  part=$packages/.$name.part
  if ! (umask 077 && tar -cf - --transform 's|^backups/.*|nms.dump|' .env "$1" |
    run_gpg $PASSPHRASE --symmetric --cipher-algo AES256 --compress-algo none -o "$part"); then
    rm -f "$part"
    echo "Peringatan: paket backup untuk server lain gagal dibuat." >&2
    return 0
  fi
  echo "$name $(stat -c %s "$part") $(sha256sum <"$part" | cut -d' ' -f1)" >"$part.latest"
  chgrp nms-backup "$part" "$part.latest"
  chmod 640 "$part" "$part.latest"
  mv "$part" "$packages/$name"
  mv "$part.latest" $packages/latest
  # Termasuk sisa yang terputus, misalnya karena server mati.
  find $packages -name '.nms-*' -mmin +600 -delete
  find $packages -name 'nms-*.gpg' ! -name "$name" -delete
}

backup() {
  say "Mencadangkan database"
  local file kept=0 total=0 path
  install -d -m 700 backups
  file=backups/nms-$(date +%Y%m%d-%H%M%S).dump
  if ! (umask 077 && docker compose exec -T postgres pg_dump -U nms -Fc nms >"$file.part"); then
    rm -f "$file.part"
    record_backup down
    die "backup gagal."
  fi
  mv "$file.part" "$file"
  record_backup ok
  find backups -name 'nms-*.dump' -mtime +$KEEP_BACKUPS_DAYS -delete
  while IFS= read -r path; do
    kept=$((kept + 1))
    total=$((total + $(stat -c %s "$path")))
    if [ $kept -gt 3 ] && [ $total -gt $((KEEP_BACKUPS_MB * 1000000)) ]; then rm -f "$path"; fi
  done < <(find backups -name 'nms-*.dump' | sort -r)
  package_offsite "$file"
  echo "$DIR/$file"
}

ask_passphrase() {
  local first second
  [ -t 0 ] || die "jalankan lewat terminal supaya kata sandi pemulihan bisa diketik."
  echo "Buat kata sandi pemulihan, minimal 12 karakter. Tanpa kata sandi ini backup di server lain tidak bisa dibuka."
  echo "Simpan di luar server ini, dan jangan dikirim lewat chat. Ketikannya tidak terlihat."
  while :; do
    IFS= read -rs -p "Kata sandi pemulihan: " first && echo
    IFS= read -rs -p "Ketik sekali lagi: " second && echo
    if [ ${#first} -lt 12 ]; then
      echo "Terlalu pendek."
    elif [ "$first" != "$second" ]; then
      echo "Tidak sama."
    else
      break
    fi
  done
  (umask 077 && printf '%s\n' "$first" >$PASSPHRASE)
}

enable_offsite() { # kunci-publik
  local pattern='^ssh-ed25519 [A-Za-z0-9+/=]+( [A-Za-z0-9@._-]+)?$'
  [[ $1 =~ $pattern ]] || die "kuncinya tidak dikenal. Salin seluruh perintah yang ditampilkan watchdog.sh, termasuk tanda kutipnya."
  command -v gpg >/dev/null || apt_install gpg gpg-agent
  id nms-backup >/dev/null 2>&1 || useradd --system --user-group --home-dir $OFFSITE --shell /bin/sh nms-backup
  # Tidak punya password, tetapi tidak dianggap terkunci oleh sshd.
  usermod -p '*' nms-backup
  install -d -m 750 -o root -g nms-backup $OFFSITE $OFFSITE/.ssh $OFFSITE/packages
  echo "restrict,command=\"/bin/sh $DIR/deploy/offsite-send.sh\" $1" >$OFFSITE/.ssh/authorized_keys
  chgrp nms-backup $OFFSITE/.ssh/authorized_keys
  chmod 640 $OFFSITE/.ssh/authorized_keys
  [ -s $PASSPHRASE ] || ask_passphrase
  backup
  [ -s $OFFSITE/packages/latest ] || die "paket backup belum jadi; lihat peringatan di atas."
  say "Selesai. Kembali ke server penjaga, lalu tekan Enter di sana."
}

# Buka paket ke $1. Isinya baru dipakai setelah gpg memastikan paketnya utuh.
open_package() { # tujuan paket
  local passphrase
  [ -t 0 ] || die "jalankan lewat terminal supaya kata sandi pemulihan bisa diketik."
  IFS= read -rs -p "Kata sandi pemulihan: " passphrase && echo
  printf '%s\n' "$passphrase" >"$1/passphrase"
  run_gpg "$1/passphrase" --decrypt -o "$1/package.tar" "$2" || die "kata sandi salah, atau paketnya rusak. Tidak ada yang diubah."
  tar -xf "$1/package.tar" -C "$1" .env nms.dump || die "isi paket tidak lengkap. Tidak ada yang diubah."
  rm -f "$1/package.tar" "$1/passphrase"
}

restore_package() { # paket
  local key
  WORK=$(mktemp -d /var/tmp/nms-restore.XXXXXX)
  trap 'rm -rf "$WORK"' EXIT
  open_package "$WORK" "$1"
  key=$(sed -n 's/^SNMP_CRYPTO_KEY=//p' "$WORK/.env" | tail -n 1)
  [ -n "$key" ] || die "paket tidak memuat SNMP_CRYPTO_KEY. Tidak ada yang diubah."
  if [ -e .env ]; then
    confirm "Seluruh isi database NMS di server ini diganti dengan isi $1."
    docker compose up -d --wait postgres
    (backup) || confirm "Database yang sekarang tidak bisa dicadangkan, jadi isinya akan hilang."
    docker compose --profile "*" stop api worker collector vpn-gateway
    # Password database tetap yang lama; hanya kunci pembuka kredensial yang harus cocok dengan isi backup. Diganti
    # setelah isi lama dicadangkan bersama kunci lamanya.
    set_env SNMP_CRYPTO_KEY "$key"
  else
    install -m 600 "$WORK/.env" .env
    if vpn_enabled; then enable_vpn; fi
    docker compose up -d --wait postgres
  fi
  say "Memulihkan database"
  docker compose exec -T postgres dropdb -U nms --maintenance-db postgres --if-exists --force nms
  docker compose exec -T postgres createdb -U nms --maintenance-db postgres nms
  docker compose exec -T postgres pg_restore -U nms -d nms --exit-on-error <"$WORK/nms.dump"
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

# Satu pemasangan pada satu waktu, dari terminal maupun web. Kunci lepas sendiri saat proses berakhir.
lock() {
  [ -z "${NMS_LOCKED:-}" ] || return 0
  exec 9>$LOCK
  flock -n 9 || return 1
  export NMS_LOCKED=1
}

# Tulis stdin ke status/NAMA sekaligus, supaya API tidak pernah membaca berkas setengah jadi.
write_status() {
  cat >"$UPDATE/status/.$1.new"
  chmod 644 "$UPDATE/status/.$1.new"
  mv "$UPDATE/status/.$1.new" "$UPDATE/status/$1"
}

prepare_update_dirs() {
  install -d -m 755 $UPDATE $UPDATE/status
  # uid container api.
  install -d -m 700 -o 10001 -g 10001 $UPDATE/request
}

# Nomor versi X.Y.Z: X.Y dari deploy/version, Z jumlah commit setelah berkas itu terakhir diubah.
# Kosong untuk commit sebelum berkas itu ada.
version_of() { # commit
  local base since
  base=$(git -C $DIR show "$1:deploy/version" 2>/dev/null) || return 0
  if ! [[ $base =~ ^[0-9]+\.[0-9]+$ ]]; then
    echo "Peringatan: isi deploy/version di commit $1 bukan X.Y." >&2
    return 0
  fi
  since=$(git -C $DIR log -n 1 --format=%H "$1" -- deploy/version)
  echo "v$base.$(git -C $DIR rev-list --count "$since..$1")"
}

# Bandingkan versi yang berjalan dengan GitHub.
check_update() {
  local current latest newest commit version building= error=
  timeout 60 git -C $DIR fetch -q origin || error="GitHub tidak bisa dihubungi dari server."
  current=$(cat $UPDATE/status/deployed 2>/dev/null || true)
  newest=$(git -C $DIR rev-parse origin/HEAD)
  latest=$(installable "${current:-$newest}")
  if [ "$latest" != "$newest" ]; then
    building=$(version_of "$newest")
    building=${building:-${newest:0:7}}
  elif [ -z "$error" ] && [ "$latest" != "$current" ] && ! images_ready "$latest"; then
    error="Hasil rakitan GitHub untuk versi terbaru tidak tersedia, jadi server akan merakit sendiri (bisa 30 menit atau lebih)."
  fi
  for commit in $current $latest $(git -C $DIR rev-list -n 30 "${current:-$latest}..$latest"); do
    version=$(version_of "$commit")
    if [ -n "$version" ]; then printf '%s\t%s\n' "$commit" "$version"; fi
  done | write_status versions
  if [ -n "$current" ]; then
    git -C $DIR log -n 30 --format='%H%x09%ct%x09%s' "$current..$latest" | write_status commits
  fi
  printf 'latest=%s\nbuilding=%s\nchecked_at=%s\nerror=%s\n' "$latest" "$building" "$(date +%s)" "$error" | write_status check
}

write_run() { # state finished_at
  printf 'state=%s\nstarted_at=%s\nfinished_at=%s\n' "$1" "$RUN_STARTED" "$2" | write_status run
}

# Log dibaca admin di web, jadi nilai rahasia dari .env disamarkan.
redact() {
  local line value secrets=()
  while IFS= read -r value; do
    if [ ${#value} -ge 6 ]; then secrets+=("$value"); fi
  done < <(sed -nE 's/^[A-Z_]*(KEY|SECRET|PASSWORD|TOKEN)[A-Z_]*=//p' $DIR/.env)
  while IFS= read -r line || [ -n "$line" ]; do
    for value in ${secrets[@]+"${secrets[@]}"}; do line=${line//"$value"/***}; done
    printf '%s\n' "$line"
  done
}

update_from_web() {
  local state=success
  RUN_STARTED=$(date +%s)
  : | write_status log
  write_run running ""
  bash $DIR/deploy.sh install </dev/null 2>&1 | redact >>$UPDATE/status/log || state=failed
  write_run $state "$(date +%s)"
}

# Pembaruan yang terputus, misalnya karena server mati, tidak boleh tampak berjalan selamanya.
close_interrupted_run() {
  grep -qx state=running $UPDATE/status/run 2>/dev/null || return 0
  RUN_STARTED=$(sed -n 's/^started_at=//p' $UPDATE/status/run)
  printf '\nGAGAL: pembaruan terputus sebelum selesai.\n' >>$UPDATE/status/log
  write_run failed "$(date +%s)"
}

# Dijalankan systemd saat ada berkas permintaan. Hanya keberadaan berkasnya yang dipakai.
handle_request() {
  local wanted=check
  if [ -e $UPDATE/request/update ] || [ -L $UPDATE/request/update ]; then wanted=update; fi
  if ! lock; then
    # Biarkan permintaannya; dicoba lagi setelah pemasangan dari terminal selesai.
    sleep 10
    return 0
  fi
  rm -rf $UPDATE/request/update $UPDATE/request/check
  close_interrupted_run
  if [ $wanted = update ]; then update_from_web; else check_update; fi
  # Batasi laju bila permintaan datang bertubi-tubi.
  sleep 2
}

# Layanan systemd untuk tombol di web. Tanpa systemd, pembaruan tetap lewat terminal.
install_updater() {
  if [ ! -d /run/systemd/system ]; then
    echo "Peringatan: systemd tidak ada, jadi pembaruan dari web tidak tersedia."
    return 0
  fi
  local name
  for name in request check; do
    cat >/etc/systemd/system/nms-$name.service <<UNIT
# Dibuat oleh $DIR/deploy.sh; perubahan manual akan tertimpa.
[Unit]
Description=NMS: pembaruan ($name)
Wants=network-online.target
After=network-online.target docker.service
StartLimitIntervalSec=0

[Service]
Type=oneshot
Environment=HOME=/root NMS_DOMAIN=$DOMAIN
ExecStart=/bin/bash $DIR/deploy.sh $name
UNIT
  done
  cat >/etc/systemd/system/nms-request.path <<UNIT
[Unit]
Description=NMS: permintaan pembaruan dari web

[Path]
PathExists=$UPDATE/request/update
PathExists=$UPDATE/request/check

[Install]
WantedBy=multi-user.target
UNIT
  cat >/etc/systemd/system/nms-check.timer <<UNIT
[Unit]
Description=NMS: periksa versi baru

[Timer]
OnCalendar=*:0/5
RandomizedDelaySec=60

[Install]
WantedBy=timers.target
UNIT
  systemctl daemon-reload
  systemctl enable -q nms-request.path nms-check.timer
  systemctl restart nms-request.path nms-check.timer
}

main() {
  [ "$(id -u)" = 0 ] || die "jalankan dengan sudo."
  case ${1:-install} in
    backup)
      cd $DIR
      backup
      ;;
    offsite)
      [ -e $DIR/.env ] || die "NMS belum terpasang di server ini."
      cd $DIR
      enable_offsite "${2:-}"
      ;;
    request) handle_request ;;
    check)
      lock || exit 0
      close_interrupted_run
      check_update
      ;;
    install | vpn | restore)
      local package=
      if [ "${1:-}" = restore ]; then
        [ -f "${2:-}" ] || die "sebutkan paketnya, misalnya: sudo bash deploy.sh restore nms-20261231-023000.gpg"
        package=$(realpath "$2")
      fi
      lock || die "pemasangan lain sedang berjalan. Tunggu sampai selesai."
      command -v apt-get >/dev/null || die "skrip ini untuk Ubuntu atau Debian."
      check_resources
      check_clock
      install_packages
      command -v curl >/dev/null || apt_install curl
      [ -z "$package" ] || command -v gpg >/dev/null || apt_install gpg gpg-agent
      fetch_code
      # Lanjutkan dengan versi skrip yang baru diambil.
      exec bash $DIR/deploy.sh continue "${1:-install}" "$package"
      ;;
    continue)
      lock || die "pemasangan lain sedang berjalan. Tunggu sampai selesai."
      cd $DIR
      if [ "${2:-}" = restore ]; then restore_package "$3"; fi
      write_env
      if [ "${2:-}" = vpn ]; then enable_vpn; fi
      write_internal_certificate
      prepare_update_dirs
      start_stack
      git rev-parse HEAD | write_status deployed
      setup_https
      schedule_backup
      install_updater
      check_update
      create_admin
      say "Selesai: https://$DOMAIN"
      if vpn_enabled; then echo "VPN aktif. Buka UDP $(env_value VPN_PORT | grep . || echo 51820) di firewall, lalu atur site di menu VPN / Site."; fi
      if [ "${2:-}" = restore ]; then
        echo "Bila ini server baru, jalankan lagi watchdog.sh di server penjaga supaya backup-nya diambil dari sini."
      elif [ ! -s $PASSPHRASE ]; then
        echo "Backup hanya ada di server ini. Pasang penjaga di server lain: lihat Docs/DEPLOYMENT.md, bagian Penjaga."
      fi
      ;;
    *) die "argumen: (kosong) | backup | vpn | offsite KUNCI | restore PAKET" ;;
  esac
}

main "$@"
