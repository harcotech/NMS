# Laporan Phase 1 — Workspace, Konfigurasi, dan Database

Tanggal: 2026-12-24.

## Yang dibuat

- **Workspace Cargo:** `crates/shared`, `crates/api`, `crates/worker`; `crates/snmp-spike` ikut sebagai anggota.
- **`shared`:** konfigurasi dari environment, `AppError`, enkripsi AES-256-GCM, logging pretty/JSON, pool dan migrasi DB,
  sinyal shutdown.
- **`api`:** `GET /api/v1/health` (200, atau 503 bila DB mati) dan perintah `nms-api migrate`.
- **`worker`:** hanya memvalidasi konfigurasi dan koneksi DB, lalu menunggu sinyal berhenti. Polling dikerjakan di Phase 3.
- **`migrations/`:** 4 migrasi untuk 9 tabel di Bagian 4.2.
- **`docker-compose.yml`:** PostgreSQL 17 dan agen net-snmp (profil `snmp`), hanya terbuka di `127.0.0.1`.

## Verifikasi

- `cargo fmt --check`: lolos.
- `cargo clippy --workspace --all-targets -- -D warnings`: lolos, tanpa warning.
- `cargo test --workspace`: 41 lolos, 0 gagal (8 konfigurasi/kripto, 5 skema DB, 2 API, 26 SNMP).
- 243 paket dicek ke OSV: 0 advisory.

Diuji langsung pada proses yang berjalan:

| Kondisi | Hasil |
| --- | --- |
| Migrasi dari database kosong, lalu diulang | Berhasil; pengulangan tidak mengubah apa pun |
| Health check, DB hidup | 200, sekitar 10 ms |
| Health check, DB dimatikan | 503 dalam 2 detik; API tetap hidup |
| DB dihidupkan lagi | 200 tanpa restart API |
| `SNMP_CRYPTO_KEY` kosong | API menolak start |
| Password DB dan kunci di log API atau berkas yang akan di-commit | Tidak ditemukan |

## Checklist Gate 1

- **Constraint dan index:** `(interface_id, collected_at DESC)` dan `(device_id, collected_at DESC)` ada; unique
  `(device_id, if_index)` diuji. Hapus perangkat ikut menghapus interface dan metriknya; hapus user hanya mengosongkan
  `acknowledged_by`.
- **Enkripsi:** nonce acak per nilai (1.000 enkripsi tanpa pengulangan). Input terpotong, diubah, salah kunci, atau
  dipindah ke perangkat lain menghasilkan error, bukan panic.
- **Secret default:** tidak ada. Aplikasi dan compose gagal start bila nilainya kosong.

## Perbedaan dari rencana (mohon disetujui)

1. **Kolom `nonce_meta` dihapus.** Setiap kolom terenkripsi menyimpan versi dan nonce-nya sendiri, karena satu perangkat
   bisa punya beberapa nilai terenkripsi dan masing-masing wajib memakai nonce berbeda.
2. **Counter octets memakai `numeric(20,0)`,** bukan `bigint`, karena Counter64 bisa melebihi batas `bigint`.
3. **Satu alert aktif per kondisi mencakup status `acknowledged`,** bukan hanya `open`, supaya alert yang sudah ditandai
   tidak dibuat ulang.
4. **`sqlx` tanpa TLS.** Cukup selama DB berada di jaringan Docker yang sama. Bila DB dipindah ke server lain, TLS harus
   ditambahkan.

5. **`chrono` tidak dipakai,** karena sudah tidak dirawat (RUSTSEC-2026-0543). Usulan pengganti saat Phase 2 butuh tipe
   waktu: crate `time`, yang didukung `sqlx`.

## Risiko dan TODO

- `SNMP_CRYPTO_KEY` harus dicadangkan terpisah dari database. Bila hilang, kredensial SNMP tersimpan tidak bisa dibuka.
- Rotasi kunci belum ada; byte versi pada format tersimpan disiapkan untuk itu.
- `alert_rules` masih kosong; nilai awalnya diisi di Phase 3.
- SIGTERM (`docker stop`) belum diuji karena hanya ada di Linux; diuji saat image dibuat di Phase 6.
- Build Windows bergantung pada linker dan pustaka di `~/.cargo` (lihat `CLAUDE.md`).
- Uji switch nyata tetap wajib sebelum Phase 3.

## Status Gate 1

- [x] Owner menyetujui Phase 1 beserta lima perbedaan di atas pada 2026-12-24. Phase 2 boleh dimulai.
