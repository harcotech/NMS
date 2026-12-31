#!/usr/bin/env bash
# Penjaga NMS dari luar. Pasang di server LAIN, misalnya VPS WAHA, bukan di server NMS.
#
#   sudo bash watchdog.sh          pasang, atau perbarui skrip ini
#   sudo bash watchdog.sh status   keadaan terakhir
#
# - Tiap menit memeriksa NMS. Bila bermasalah lebih dari 2 menit, dan saat pulih, grup WhatsApp dikabari.
# - Tiap jam mengambil backup terenkripsi terbaru dari server NMS. Server ini tidak bisa membukanya.
#
# Perintah internal untuk systemd: check, pull. Berjalan sebagai pengguna nms-watchdog, tanpa hak root.
set -euo pipefail

NAME=nms-watchdog
LIB=/usr/local/lib/$NAME
CONFIG=/etc/$NAME.conf
STATE=/var/lib/$NAME
DOWN_AFTER=120
# Backup NMS dibuat sekali sehari; NMS sendiri sudah mengabari setelah 26 jam.
STALE_AFTER=$((30 * 3600))
KEEP_DAYS=14
# Di atas ini backup tertua dihapus lebih awal, tetapi tiga terbaru selalu disimpan.
KEEP_MB=5000
# Ruang yang selalu disisakan untuk aplikasi lain di server ini.
SPARE_MB=2000

say() { printf '\n==> %s\n' "$*"; }
die() { printf '\nGAGAL: %s\n' "$*" >&2; exit 1; }
warn() { echo "$*" >&2; }

load_config() {
  [ -r $CONFIG ] || die "penjaga belum dipasang, atau perintah ini perlu sudo."
  # Hanya bisa ditulis root.
  # shellcheck source=/dev/null
  . $CONFIG
}

clock() { TZ=$TIMEZONE date -d "@$1" '+%H:%M:%S %Z'; }
day_clock() { TZ=$TIMEZONE date -d "@$1" '+%d/%m/%Y %H:%M %Z'; }

duration() { # detik
  local minutes=$((($1 + 30) / 60))
  if [ $minutes -lt 60 ]; then echo "$minutes menit"; else echo "$((minutes / 60)) jam $((minutes % 60)) menit"; fi
}

json() { # teks
  local text=${1//\\/\\\\}
  text=${text//\"/\\\"}
  printf '"%s"' "${text//$'\n'/\\n}"
}

# API key lewat berkas supaya tidak terlihat di daftar proses.
waha() { # path argumen-curl...
  curl -fsS -m 20 -H @<(printf 'X-Api-Key: %s\n' "$WA_API_KEY") "${@:2}" "$WA_BASE_URL$1"
}

send() { # teks
  waha /api/sendText -o /dev/null -H 'Content-Type: application/json' \
    -d "{\"session\":$(json "$WA_SESSION"),\"chatId\":$(json "$WA_GROUP_ID"),\"text\":$(json "$1")}"
}

notify() { # teks
  local file
  file=$STATE/outbox/$(date +%s%N)
  printf '%s' "$1" >"$file.part"
  mv "$file.part" "$file.txt"
}

# Kirim berurutan. Yang gagal dicoba lagi menit berikutnya, dan dibuang setelah sehari.
flush() {
  local file
  exec 8>$STATE/outbox/.lock
  flock -n 8 || return 0
  find $STATE/outbox -name '*.txt' -mmin +1440 -delete
  for file in $STATE/outbox/*.txt; do
    [ -e "$file" ] || return 0
    if ! send "$(<"$file")"; then
      warn "pesan WhatsApp belum terkirim; dicoba lagi menit berikutnya"
      return 0
    fi
    rm -f "$file"
  done
}

# Cetak sebabnya bila NMS bermasalah; kosong bila sehat.
probe() {
  local reply code status=0
  reply=$(curl -s -m 10 -w '\n%{http_code}' "$NMS_URL/api/v1/health") || status=$?
  code=${reply##*$'\n'}
  case $status in
    0) ;;
    6) echo "Alamatnya tidak ditemukan (DNS)." && return ;;
    7) echo "Server menolak sambungan." && return ;;
    28) echo "Tidak ada jawaban dalam 10 detik." && return ;;
    35 | 51 | 58 | 60) echo "Sertifikat HTTPS bermasalah." && return ;;
    *) echo "Sambungan gagal (curl $status)." && return ;;
  esac
  case $code:$reply in
    200:*'"worker":"down"'*) echo "Web masih terbuka, tetapi pemantaunya (worker) berhenti." ;;
    200:*'"status":"ok"'*) ;;
    503:*'"database":"down"'*) echo "Database NMS tidak menjawab." ;;
    200:*) echo "Jawabannya bukan dari NMS." ;;
    *) echo "Server menjawab HTTP $code." ;;
  esac
}

# Supaya internet server ini yang putus tidak dilaporkan sebagai NMS mati.
online() {
  curl -s -m 10 -o /dev/null https://www.google.com/generate_204 || curl -s -m 10 -o /dev/null https://1.1.1.1/
}

check() {
  load_config
  local cause now since= told=
  cause=$(probe)
  now=$(date +%s)
  if [ -e $STATE/down ]; then read -r since told <$STATE/down; fi
  if [ -z "$cause" ]; then
    echo "$now" >$STATE/last_ok
    if [ -n "$told" ]; then
      notify "[UP] NMS berjalan lagi
Bermasalah $(duration $((now - since))), sejak $(clock "$since").
Pulih: $(clock "$now")"
    fi
    rm -f $STATE/down
  elif [ -z "$told" ] && ! online; then
    # Catatan sebelumnya tetap berlaku, supaya gangguan sesaat di sini tidak mengulang hitungan dari nol.
    warn "internet server ini sendiri terputus; pemeriksaan ini dilewati"
  else
    warn "NMS bermasalah: $cause"
    since=${since:-$now}
    if [ -z "$told" ] && [ $((now - since)) -ge $DOWN_AFTER ]; then
      told=told
      notify "[DOWN] NMS bermasalah
$cause
Sejak: $(clock "$since")
Selama ini terjadi, gangguan perangkat mungkin tidak dikabarkan."
    fi
    echo "$since $told" >$STATE/down
  fi
  flush
}

remote() { # latest|get
  timeout 3600 ssh -F none -i $STATE/ssh/id_ed25519 -p "$SSH_PORT" -o IdentitiesOnly=yes -o BatchMode=yes \
    -o ConnectTimeout=15 -o ServerAliveInterval=15 -o ServerAliveCountMax=4 \
    -o UserKnownHostsFile=$STATE/ssh/known_hosts -o StrictHostKeyChecking="${TRUST_HOST:-yes}" \
    "nms-backup@$SSH_HOST" "$1"
}

# Isi dari server NMS tidak dipercaya: nama dan ukurannya diperiksa dulu, supaya server NMS yang dibobol tidak bisa
# menulis ke tempat lain atau memenuhi disk server ini.
receive() { # baris-latest
  local name size hash part free
  local pattern='^nms-[0-9]{8}-[0-9]{6}\.gpg [0-9]{1,12} [0-9a-f]{64}$'
  [[ $1 =~ $pattern ]] || { echo "jawaban server NMS tidak dikenal" && return 1; }
  read -r name size hash <<<"$1"
  [ ! -e "$STATE/backups/$name" ] || return 0
  free=$(df -Pm $STATE/backups | awk 'NR == 2 { print $4 }')
  if [ $((size / 1000000 + SPARE_MB)) -gt "$free" ]; then
    echo "disk server penjaga hampir penuh (sisa $free MB)"
    return 1
  fi
  part=$STATE/backups/.part
  if ! remote get 2>/dev/null | { read -r line && [ "$line" = "$1" ] && head -c $((size + 1)); } >$part; then
    echo "pengiriman terputus"
    return 1
  fi
  if [ "$(stat -c %s $part)" != "$size" ] || [ "$(sha256sum <$part | cut -d' ' -f1)" != "$hash" ]; then
    echo "isi yang diterima tidak utuh"
    return 1
  fi
  mv $part "$STATE/backups/$name"
  date +%s >$STATE/last_backup
}

prune() {
  local path kept=0 total=0
  find $STATE/backups -name 'nms-*.gpg' | sort -r | while IFS= read -r path; do
    kept=$((kept + 1))
    total=$((total + $(stat -c %s "$path")))
    if [ $kept -gt 3 ] && { [ $total -gt $((KEEP_MB * 1000000)) ] || [ -n "$(find "$path" -mtime +$KEEP_DAYS)" ]; }; then
      rm -f "$path"
    fi
  done
}

pull() {
  load_config
  local latest cause= last
  exec 7>$STATE/backups/.lock
  flock -n 7 || return 0
  if latest=$(remote latest 2>$STATE/ssh/error); then
    cause=$(receive "$latest") || true
  else
    cause="server NMS tidak bisa dihubungi lewat SSH: $(tail -n 1 $STATE/ssh/error | tr -d '\r' | cut -c1-200)"
    if grep -q 'Host key verification failed' $STATE/ssh/error; then
      cause="kunci SSH server NMS berubah. Bila server-nya memang baru diganti, jalankan lagi watchdog.sh di server ini"
    fi
  fi
  rm -f $STATE/backups/.part
  prune
  printf '%s' "$cause" >$STATE/backup_error
  [ -z "$cause" ] || warn "backup belum terambil: $cause"
  # Belum pernah berhasil berarti pemasangannya memang belum selesai.
  if [ -e $STATE/last_backup ]; then
    last=$(<$STATE/last_backup)
    if [ $(($(date +%s) - last)) -lt $STALE_AFTER ]; then
      if [ -e $STATE/stale ]; then
        notify "[SELESAI] Salinan backup NMS di luar server sudah terbaru lagi"
        rm -f $STATE/stale
      fi
    elif [ ! -e $STATE/stale ]; then
      notify "[BACKUP] Salinan backup NMS di luar server terakhir dari $(day_clock "$last")
Sebab: ${cause:-server NMS tidak membuat backup baru}."
      : >$STATE/stale
    fi
  fi
  flush
  [ -z "$cause" ]
}

status() {
  load_config
  local since= told= newest count
  echo "== NMS: $NMS_URL"
  if [ -e $STATE/down ]; then
    read -r since told <$STATE/down
    echo "bermasalah sejak $(day_clock "$since")"
  elif [ -e $STATE/last_ok ]; then
    echo "sehat, diperiksa $(day_clock "$(<$STATE/last_ok)")"
  else
    echo "belum pernah diperiksa"
  fi
  echo "== BACKUP"
  newest=$(find $STATE/backups -name 'nms-*.gpg' | sort | tail -n 1)
  count=$(find $STATE/backups -name 'nms-*.gpg' | wc -l)
  if [ -n "$newest" ]; then
    echo "$count berkas, $(du -sh $STATE/backups | cut -f1), di $STATE/backups"
    echo "terbaru: ${newest##*/}, diambil $(day_clock "$(<$STATE/last_backup)")"
  else
    echo "belum ada"
  fi
  if [ -s $STATE/backup_error ]; then echo "masalah: $(<$STATE/backup_error)"; fi
  echo "== PESAN YANG BELUM TERKIRIM: $(find $STATE/outbox -name '*.txt' | wc -l)"
  echo "== JADWAL: menit $(systemctl is-active $NAME.timer || true), backup $(systemctl is-active $NAME-pull.timer || true)"
}

ask() { # variabel pertanyaan bawaan pola
  local answer
  while :; do
    read -r -p "$2${3:+ [$3]}: " answer
    answer=${answer:-$3}
    if [[ $answer =~ $4 ]]; then break; fi
    echo "Isinya tidak dikenal."
  done
  printf -v "$1" '%s' "$answer"
}

write_config() {
  local host session
  say "Pengaturan"
  ask NMS_URL "Alamat NMS" https://nms.harco.web.id '^https?://[A-Za-z0-9.:-]+$'
  host=${NMS_URL#*://}
  ask SSH_HOST "Alamat SSH server NMS" "${host%%:*}" '^[A-Za-z0-9.:-]+$'
  ask SSH_PORT "Port SSH server NMS" 22 '^[0-9]{1,5}$'
  ask WA_BASE_URL "Alamat WAHA dari server ini" http://127.0.0.1:3000 '^https?://[A-Za-z0-9.:-]+$'
  IFS= read -rs -p "API key WAHA (tidak terlihat; kosongkan bila tidak ada): " WA_API_KEY && echo
  ask WA_SESSION "Sesi WAHA" default '^[A-Za-z0-9_-]+$'
  ask WA_GROUP_ID "ID grup WhatsApp, sama seperti di menu Notifikasi NMS" "" '^[0-9-]+@(g|c)\.us$'
  TIMEZONE=Asia/Jakarta
  session=$(waha "/api/sessions/$WA_SESSION") || true
  if [[ $session != *'"WORKING"'* ]]; then
    die "WAHA tidak bisa dipakai: alamat atau API key salah, atau sesinya belum WORKING. Jalankan lagi untuk mengulang."
  fi
  (
    umask 077
    for name in NMS_URL SSH_HOST SSH_PORT WA_BASE_URL WA_API_KEY WA_SESSION WA_GROUP_ID TIMEZONE; do
      printf '%s=%q\n' $name "${!name}"
    done >$CONFIG.new
  )
  chgrp $NAME $CONFIG.new
  chmod 640 $CONFIG.new
  mv $CONFIG.new $CONFIG
}

install_units() {
  local unit command
  for unit in $NAME $NAME-pull; do
    command=check
    [ $unit = $NAME ] || command=pull
    cat >/etc/systemd/system/$unit.service <<UNIT
# Dibuat oleh watchdog.sh; perubahan manual akan tertimpa.
[Unit]
Description=Penjaga NMS ($command)
Wants=network-online.target
After=network-online.target

[Service]
Type=oneshot
User=$NAME
ExecStart=/bin/bash $LIB/watchdog.sh $command
TimeoutStartSec=2h
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadWritePaths=$STATE
# Hanya masalah yang dicatat; tanpa ini ada tiga baris tiap menit walau semuanya sehat.
SyslogLevel=warning
LogLevelMax=warning
UNIT
  done
  cat >/etc/systemd/system/$NAME.timer <<UNIT
[Unit]
Description=Penjaga NMS: periksa tiap menit

[Timer]
OnCalendar=*:*:00
AccuracySec=5s

[Install]
WantedBy=timers.target
UNIT
  cat >/etc/systemd/system/$NAME-pull.timer <<UNIT
[Unit]
Description=Penjaga NMS: ambil backup tiap jam

[Timer]
OnCalendar=*:45
RandomizedDelaySec=300
Persistent=true

[Install]
WantedBy=timers.target
UNIT
  systemctl daemon-reload
  systemctl enable -q $NAME.timer $NAME-pull.timer
  systemctl restart $NAME.timer $NAME-pull.timer
}

connect_backup() {
  local answer
  say "Izin mengambil backup"
  echo "Jalankan perintah ini di server NMS, lalu kembali ke sini:"
  printf '\nsudo bash /opt/nms/deploy.sh offsite "%s"\n\n' "$(cat $STATE/ssh/id_ed25519.pub)"
  while :; do
    read -r -p "Tekan Enter setelah selesai, atau ketik L untuk melewati: " answer
    if [[ $answer == [lL] ]]; then
      echo "Dilewati: backup belum diambil. Jalankan skrip ini lagi untuk melanjutkan."
      return 0
    fi
    # Kunci server NMS dicatat saat ini, dan perubahannya nanti ditolak.
    rm -f $STATE/ssh/known_hosts
    if runuser -u $NAME -- env TRUST_HOST=accept-new bash $LIB/watchdog.sh pull; then break; fi
  done
  echo "Backup pertama sudah diambil. Sidik jari server NMS:"
  ssh-keygen -lf $STATE/ssh/known_hosts
}

setup() {
  local answer missing=()
  [ "$(id -u)" = 0 ] || die "jalankan dengan sudo."
  [ -t 0 ] || die "jalankan lewat terminal; ada yang perlu diketik."
  [ ! -e /opt/nms/.env ] || die "ini server NMS. Penjaga harus di server lain, supaya tetap hidup saat server ini mati."
  [ -d /run/systemd/system ] || die "skrip ini butuh systemd."
  command -v curl >/dev/null || missing+=(curl)
  command -v ssh >/dev/null || missing+=(openssh-client)
  if [ ${#missing[@]} -gt 0 ]; then
    command -v apt-get >/dev/null || die "pasang dulu: ${missing[*]}"
    apt-get update -q
    DEBIAN_FRONTEND=noninteractive apt-get install -yq --no-install-recommends "${missing[@]}"
  fi
  id $NAME >/dev/null 2>&1 ||
    useradd --system --user-group --home-dir $STATE --shell /usr/sbin/nologin $NAME
  install -d -m 700 -o $NAME -g $NAME $STATE $STATE/ssh $STATE/backups $STATE/outbox
  install -d -m 755 $LIB
  [ "$(realpath "$0")" = $LIB/watchdog.sh ] || install -m 755 "$0" $LIB/watchdog.sh
  [ -e $STATE/ssh/id_ed25519 ] ||
    runuser -u $NAME -- ssh-keygen -q -t ed25519 -N '' -C $NAME -f $STATE/ssh/id_ed25519
  if [ -e $CONFIG ]; then
    read -r -p "Pengaturan sudah ada. Isi ulang? [y/N] " answer
    if [[ $answer == [yY] ]]; then write_config; fi
  else
    write_config
  fi
  load_config
  read -r -p "Kirim pesan uji ke grup sekarang? [y/N] " answer
  if [[ $answer == [yY] ]]; then
    send "[UJI] Penjaga NMS terpasang. Bila NMS mati, kabarnya datang dari sini." || die "pesan uji gagal dikirim."
    echo "Terkirim. Pastikan pesannya masuk ke grup yang benar."
  fi
  install_units
  connect_backup
  say "Selesai. NMS diperiksa tiap menit. Keadaannya: sudo bash $LIB/watchdog.sh status"
}

case ${1:-install} in
  install) setup ;;
  check) check ;;
  pull) pull ;;
  status) status ;;
  *) die "argumen: (kosong) | status" ;;
esac
