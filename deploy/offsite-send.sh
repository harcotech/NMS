#!/bin/sh
# Satu-satunya yang bisa dijalankan kunci SSH milik penjaga (deploy/watchdog.sh). Berjalan sebagai nms-backup, yang
# hanya bisa membaca paket terenkripsi buatan `deploy.sh backup`.
set -eu
cd /var/lib/nms-offsite/packages
read -r name size hash <latest
case ${SSH_ORIGINAL_COMMAND:-} in
  latest) echo "$name $size $hash" ;;
  get)
    echo "$name $size $hash"
    exec cat "$name"
    ;;
  *)
    echo "perintah tidak dikenal" >&2
    exit 1
    ;;
esac
