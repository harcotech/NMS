# NMS — Network Monitoring System

Monitoring switch lewat SNMP v2c/v3. Rust (Axum API + worker Tokio terpisah), PostgreSQL (SQLx), React + TypeScript.

- Kontrak API: `Docs/api.md`. Produksi: `Docs/DEPLOYMENT.md`.
- Rencana dan review gate: `Docs/CLAUDE_CODE_PLAN.md` (acuan utama). `Docs/Plan.Md` adalah draf awal.
- Status: Phase 0-6 selesai; Phase 7 baru sebagian (laporan ketersediaan, CSV, dan notifikasi WhatsApp lewat WAHA), sisanya menunggu keputusan owner di `Docs/phase-7-report.md`. Pada 2026-12-24 owner meminta "langsung semua phase": fase dikerjakan berurutan tanpa menunggu persetujuan di tiap gate, tetapi tiap fase tetap diverifikasi dan dilaporkan di `Docs/phase-*-report.md`.
- Library SNMP: `async-snmp` dikunci di `=0.20.0`, hanya dipakai lewat `crates/shared/src/snmp.rs`. **Belum pernah diuji ke switch nyata** (switch belum ada); wajib lolos sebelum dipakai di produksi.

## Aturan kerja

1. Kerjakan satu fase/slice pada satu waktu, berurutan.
2. Jangan mengubah scope diam-diam. Jika desain atau dependensi bermasalah, berhenti dan laporkan opsi beserta trade-off.
3. Tidak ada placeholder palsu atau silent fallback. Error harus eksplisit dan dicatat dengan `tracing`.
4. Verifikasi sebelum menyerahkan hasil, dan lampirkan output nyata.
5. Laporan akhir fase: ringkasan perubahan, daftar file, hasil verifikasi (pass/fail + warning), risiko/TODO.

## Keamanan

- Tidak ada secret di kode, log, response API, atau commit. `.env` tidak pernah di-commit; `.env.example` tanpa nilai rahasia.
- Kredensial SNMP dienkripsi AES-256-GCM di DB dan hanya didekripsi di memori saat polling.
- Jangan mencetak tipe yang memuat kredensial dengan `{:?}` (termasuk `snmp2::v3::Security`).
- Query hanya lewat SQLx parameterized / compile-time checked.
- Tanpa `unwrap`/`expect` di kode produksi.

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
cargo run -p nms-worker -- test-notify   # pesan uji WhatsApp, butuh WAHA_URL di .env
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm --prefix frontend run dev         # http://localhost:5173, butuh API berjalan
npm --prefix frontend run build && npm --prefix frontend run lint && npm --prefix frontend test
deploy/smoke/run.sh                  # stack produksi lengkap dengan simulator, proyek sementara
docker compose --profile snmp up -d snmpd   # agen net-snmp di 127.0.0.1:1161/udp
```

- Migrasi: file baru berurutan di `migrations/`. Jangan ubah migrasi yang sudah pernah diterapkan.
- Setelah menambah migrasi, `touch crates/shared/src/db.rs` agar tertanam ulang.

## Build di Windows tanpa Visual Studio

Toolchain `stable-x86_64-pc-windows-gnullvm`, dengan isi `~/.cargo/config.toml`:

```toml
[target.x86_64-pc-windows-gnullvm]
linker = "rust-lld"
rustflags = ["-Clinker-flavor=ld.lld", "-Clink-self-contained=yes", "-Lnative=C:/Users/NAMA/.cargo/mingw-lib"]
```

`mingw-lib` berisi pustaka sistem Windows (`libbcrypt.a`, `libsecur32.a`, `libadvapi32.a`, dll.) dari paket resmi `rust-mingw` (target `x86_64-pc-windows-gnu`), dibutuhkan `sqlx` dan `rand`.
