#!/usr/bin/env bash
# Deploy hook certbot: salin sertifikat baru supaya terbaca Nginx (uid 101), lalu muat ulang.
set -euo pipefail
cd "$(dirname "$0")/.."
install -d -m 750 -o root -g 101 deploy/certs
install -m 640 -o root -g 101 "$RENEWED_LINEAGE/fullchain.pem" "$RENEWED_LINEAGE/privkey.pem" deploy/certs/
docker compose -f docker-compose.prod.yml exec -T frontend nginx -s reload
