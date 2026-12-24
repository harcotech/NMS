# Laporan Phase 6: Hardening dan Deployment

Tanggal: 2026-12-24. Panduannya ada di `Docs/DEPLOYMENT.md`.

## Ringkasan

- Image multi-stage untuk API, worker, dan frontend: 28 MB, 22 MB, dan 83 MB.
- `docker-compose.prod.yml`: container non-root, filesystem hanya-baca, tanpa capability, log dibatasi. Database berada
  di jaringan internal tanpa port, dan API hanya bisa dicapai lewat Nginx.
- Nginx: hanya HTTPS, WebSocket, gzip, batas ukuran isi, dan header keamanan termasuk CSP.
- Batas percobaan per menit: login 10 dan refresh 120 per alamat, uji SNMP 20 per user. Jawabannya 429 dengan
  `Retry-After`.
- Healthcheck untuk semua container; worker memakai berkas tanda hidup.

## Berkas

- Baru: `docker-compose.prod.yml`, `.dockerignore`, `.gitattributes`, `README.md`, `Docs/DEPLOYMENT.md`,
  `deploy/docker/{backend,frontend}.Dockerfile`, `deploy/nginx/nms.conf`, `deploy.sh`, `deploy/smoke/`,
  `crates/api/src/limit.rs`.
- Diubah: `crates/api/src/{auth,devices,error,lib,main}.rs`, `crates/shared/src/config.rs`,
  `crates/worker/src/{main,scheduler}.rs`, `.env.example`, `.gitignore`.

## Hasil verifikasi

- Format dan clippy `-D warnings` bersih; 85 test Rust dan 9 test frontend lolos.
- Kerentanan yang tercatat: 0 dari 306 paket Rust (OSV), 0 di npm.
- `deploy/smoke/run.sh`, keluar dengan kode 0:

```text
LOLOS konfigurasi compose
LOLOS semua container sehat
LOLOS non-root; database dan API tidak membuka port
LOLOS http dialihkan ke https (80 ms)
LOLOS halaman, header keamanan, dan gzip (210 ms)
LOLOS health dan penolakan tanpa login (15 ms)
LOLOS login (77 ms)
LOLOS WebSocket lewat Nginx (8 ms)
LOLOS polling simulator lewat SNMPv3 dan event langsung (12020 ms)
LOLOS percobaan login dibatasi walau alamat dipalsukan (348 ms)
LOLOS backup dan restore (1|1|4)
LOLOS worker berhenti bersih dalam 1 detik
LOLOS api berhenti bersih dalam 2 detik
LOLOS tidak ada rahasia di log
SEMUA LOLOS
```

- Percobaan pertama skrip ini gagal karena path image simulator salah; sudah diperbaiki sebelum hasil di atas.
- Frontend hasil build produksi dibuka di browser dengan CSP dari `nms.conf`: tidak ada yang diblokir.

## Belum diuji

- Switch nyata.
- VM Ubuntu sungguhan; stack ini baru dijalankan di Docker Desktop.
- Penerbitan sertifikat Let's Encrypt di server asli. Lewat `deploy.sh` (pengganti `deploy/certbot-hook.sh`), alurnya
  sudah diuji di container Ubuntu 20.04 dengan server ACME uji Pebble.
- Beban dengan banyak perangkat.

## Risiko

- Batas login per alamat tidak menahan serangan dari banyak alamat sekaligus. Password minimal 12 karakter menjadi
  penahan utamanya; bila memungkinkan, batasi akses ke jaringan kantor atau VPN.
- Hanya satu proses API dan satu worker.
