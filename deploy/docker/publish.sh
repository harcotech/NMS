#!/usr/bin/env bash
# Rakit semua image produksi dan kirim ke registry. Dijalankan GitHub Actions (.github/workflows/images.yml) di
# setiap push ke main; server mengunduh hasilnya lewat deploy.sh.
#
#   IMAGES=ghcr.io/harcotech/nms COMMIT=<sha lengkap> bash deploy/docker/publish.sh
#
# Satu paket untuk semua image, dibedakan tag COMMIT-NAMA, supaya cukup sekali dijadikan publik.
set -euo pipefail
cd "$(dirname "$0")/../.."

publish() { # nama dockerfile [pilihan...]
  local name=$1 file=$2
  shift 2
  # Label Compose: clean_images di deploy.sh hanya menghapus image lama yang berlabel ini.
  docker buildx build --pull --push --provenance=false \
    --label com.docker.compose.project=nms-prod \
    --cache-from "type=registry,ref=$IMAGES:cache-$file" \
    --file "deploy/docker/$file.Dockerfile" --tag "$IMAGES:$COMMIT-$name" "$@" .
}

save_cache() { echo "--cache-to=type=registry,ref=$IMAGES:cache-$1,mode=max"; }

# Yang pertama mengompilasi semuanya; tiga berikutnya memakai hasilnya.
publish api backend --target api --build-arg CARGO_BUILD_JOBS=4 "$(save_cache backend)"
for name in worker collector vpn-gateway; do
  publish $name backend --target $name --build-arg CARGO_BUILD_JOBS=4
done
# Harus terakhir: deploy.sh menganggap semua image siap begitu yang ini ada.
publish frontend frontend "$(save_cache frontend)"
