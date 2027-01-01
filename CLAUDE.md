# NMS — Network Monitoring System

Monitoring switch lewat SNMP v2c/v3. Rust (Axum API + worker Tokio terpisah), PostgreSQL (SQLx), React + TypeScript.

- Kontrak API: `Docs/api.md`. Produksi: `Docs/DEPLOYMENT.md`.
- Rencana dan review gate: `Docs/CLAUDE_CODE_PLAN.md` **v2.1** (acuan utama). `Docs/Plan.Md` adalah draf awal. Keduanya hanya diubah Owner/Reviewer.
- **Fase aktif: Phase 8 v2.1 (terakhir), menunggu review.** Laporan: `Docs/v2-phase-8-report.md`; sebelumnya `Docs/v2-phase-{1,2,3,4,5,6,7}-report.md` dan `Docs/PHASE0_SNMP_EVALUATION.md`.
- Peran: Owner memutuskan, Reviewer memeriksa di tiap gate, Claude Code mengerjakan satu fase per instruksi.
- Aplikasi yang sudah berjalan di server dibuat dengan penomoran fase rencana lama (`Docs/phase-*-report.md`). Rencana v2.1 menambah kemampuan di atasnya; jangan membuat ulang atau merusak yang sudah jalan.
- Library SNMP: `async-snmp` dikunci di `=0.20.0`, hanya dipakai lewat `crates/shared/src/snmp.rs`. **Belum pernah diuji ke switch nyata** (switch belum ada); wajib lolos sebelum dipakai di produksi.

## Struktur workspace

- `crates/shared`: konfigurasi, kripto, database, klien SNMP, event. `crates/api`: REST dan WebSocket. `crates/worker`: polling, verifikasi port, status jalur, alert, notifikasi, pemeriksaan layanan (website, port, ping), dan pembacaan Netwatch MikroTik. Satu-satunya penulisan ke perangkat adalah `ports` (Disable dan Enable port lewat SSH dengan templat perintah tetap), dan hanya untuk port yang dipilih admin; jangan menambah perintah bebas atau `set` SNMP. Status jalur hanya diubah lewat `correlate::apply`; semua pesan keluar lewat `notification_outbox` dan dikirim `notify`, termasuk perintah sirine ke relay (`siren`).
- `crates/collector`: penerima trap dan syslog. Tidak pernah mengubah status port; itu tugas polling. Di produksi hanya berjalan dengan `COMPOSE_PROFILES=collector`.
- `crates/vpn-gateway`: memasang site dari `vpn_peers` ke WireGuard. **Satu-satunya container dengan `NET_ADMIN`**; jangan pernah memberikannya ke `api` atau `frontend`. Aturan kunci, CIDR, dan config ada di `crates/shared/src/vpn.rs`. Worker dan collector menumpang jaringannya lewat `deploy/vpn.yml`; `api` tidak, jadi uji SNMP ke site dititipkan ke worker.
- `frontend/`: React. `migrations/`: SQLx. `deploy/` dan `deploy.sh`: produksi. Image dirakit GitHub di setiap push ke `main`
  (`.github/workflows/images.yml`, `deploy/docker/publish.sh`) dan diunduh server.
- `scripts/snmp-spike`: PoC untuk uji ke switch nyata, bukan kode produksi dan di luar workspace.

## Aturan kerja

1. Kerjakan hanya satu fase/slice aktif. Jangan lanjut ke fase berikutnya tanpa persetujuan Reviewer.
2. Jangan mengubah scope diam-diam. Jika desain atau dependensi bermasalah, berhenti dan laporkan opsi beserta trade-off.
3. Tidak ada placeholder palsu atau silent fallback. Error harus eksplisit dan dicatat dengan `tracing`.
4. Verifikasi sebelum menyerahkan hasil, dan lampirkan output nyata. Yang tidak bisa dijalankan ditandai `PENDING`, bukan dianggap lolos.
5. Laporan akhir fase: ringkasan perubahan, daftar file, hasil verifikasi (pass/fail/pending), risiko/TODO.

## Keamanan

- Tidak ada secret di kode, log, response API, atau commit. `.env` tidak pernah di-commit; `.env.example` tanpa nilai rahasia.
- Kredensial SNMP dienkripsi AES-256-GCM di DB dan hanya didekripsi di memori saat polling.
- Token WhatsApp dan Telegram: diperlakukan sama. Bila disimpan di DB, wajib AES-256-GCM; tidak pernah masuk log atau response.
- WebSocket hanya lewat tiket sekali pakai (`POST /api/v1/auth/ws-ticket`).
- Jangan mencetak tipe yang memuat kredensial dengan `{:?}` (termasuk `snmp2::v3::Security`).
- Query hanya lewat SQLx parameterized / compile-time checked.
- Tanpa `unwrap`/`expect` di kode produksi.

## Waktu

- Database selalu UTC `TIMESTAMPTZ`. Tampilan dan pesan memakai `APP_TIMEZONE` (bawaan `Asia/Jakarta`), format `HH:mm:ss WIB`.
- Simpan waktu kejadian dan waktu diterima secara terpisah untuk trap dan syslog; jam perangkat bisa salah.

## Konvensi

- Path dan nama file baru: huruf kecil. File di `Docs/` yang sudah ada tetap.
- Package manager frontend: `npm`.
- Dokumen dalam bahasa Indonesia; identifier kode dalam bahasa Inggris.

## Command

Dari root repo. Test DB butuh PostgreSQL berjalan dan `DATABASE_URL` di `.env`; tiap test memakai database sementara sendiri.

```sh
docker compose up -d --wait postgres
cargo run -p nms-api -- migrate      # terapkan migrasi
cargo run -p nms-api -- create-admin USERNAME EMAIL   # password diminta di terminal
cargo run -p nms-api                 # GET http://127.0.0.1:8080/api/v1/health
cargo run -p nms-worker
cargo run -p nms-collector           # butuh COLLECTOR_ALLOWED_CIDRS di .env
cargo run -p nms-worker -- test-notify   # pesan uji ke semua kanal, butuh WA_BASE_URL di .env dan database
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm --prefix frontend run dev         # http://localhost:5173, butuh API berjalan
npm --prefix frontend run build && npm --prefix frontend run lint && npm --prefix frontend test
deploy/smoke/vpn.sh                  # tunnel WireGuard sungguhan ke site tiruan
deploy/smoke/run.sh                  # stack produksi lengkap dengan simulator, proyek sementara
docker compose --profile snmp up -d snmpd   # agen net-snmp di 127.0.0.1:1161/udp
```

- Migrasi: file baru berurutan di `migrations/`. Jangan ubah migrasi yang sudah pernah diterapkan.
- Migrasi baru tertanam ulang otomatis lewat `crates/shared/build.rs`; tidak perlu `touch` manual.

## Build di Windows tanpa Visual Studio

Toolchain `stable-x86_64-pc-windows-gnullvm`, dengan isi `~/.cargo/config.toml`:

```toml
[target.x86_64-pc-windows-gnullvm]
linker = "rust-lld"
rustflags = ["-Clinker-flavor=ld.lld", "-Clink-self-contained=yes", "-Lnative=C:/Users/NAMA/.cargo/mingw-lib"]
```

`mingw-lib` berisi pustaka sistem Windows (`libbcrypt.a`, `libsecur32.a`, `libadvapi32.a`, dll.) dari paket resmi `rust-mingw` (target `x86_64-pc-windows-gnu`), dibutuhkan `sqlx` dan `rand`.
