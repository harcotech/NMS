# Laporan Phase 2 (rencana v2.1)

Tanggal: 2026-12-25. Owner meminta Phase 2 dikerjakan setelah laporan Phase 1, jadi Gate 1 beserta empat keputusannya
dianggap disetujui. Login, role, user, dan perangkat sudah ada dari rencana lama dan hanya diperluas.

## Perubahan

- **POP:** `/pops` (daftar, buat, ubah, hapus). Perangkat punya `pop_id` dan bisa disaring per POP.
- **Jalur antar-switch:** `/links`. Tiap sisi menampilkan POP, perangkat, dan port.
- **Maintenance:** `POST` dan `DELETE /devices/{id}/maintenance` serta `/links/{id}/maintenance`.
- **Worker:** notifikasi WhatsApp yang sekarang berjalan ditahan selama maintenance.
- Tipe frontend dan `Docs/api.md` diperbarui. Tidak ada migrasi atau dependensi baru.

Berkas baru: `crates/api/src/{pops,links,maintenance}.rs`, `crates/api/tests/links.rs`.
Berkas diubah: `crates/api/src/{devices,error,lib}.rs`, `crates/worker/src/notify.rs`, `crates/worker/tests/notify.rs`,
`frontend/src/lib/{api,lib.test}.ts`, `Docs/api.md`, `CLAUDE.md`.

## Keputusan yang perlu ditinjau

1. **Role:** POP dan jalur hanya diubah admin. Operator boleh memulai dan mengakhiri maintenance.
2. **Maintenance paling lama 7 hari** dan selalu berakhir sendiri.
3. **Alert yang masih terbuka dikirim setelah maintenance berakhir.** Gangguan yang muncul dan pulih selama
   maintenance hanya tercatat, tidak dikirim.
4. **Maintenance jalur** hanya menahan alert kedua portnya, bukan alert perangkat mati.
5. **Kedua ujung jalur harus di perangkat berbeda.** Diperiksa API, bukan constraint database.
6. Mengganti port jalur mengembalikan statusnya ke `unknown`.

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, `clippy -D warnings` | PASS |
| `cargo test --workspace` | PASS, 106 test (4 baru) |
| Hak akses admin, operator, viewer, dan tanpa login pada endpoint baru | PASS |
| Validasi jalur: port sama, perangkat sama, port tidak ada, port terpakai di sisi mana pun | PASS |
| Pesan ditahan selama maintenance dan dikirim setelahnya, ke WAHA tiruan | PASS |
| Kredensial SNMP terenkripsi dan tidak muncul di response (test lama) | PASS |
| Build, lint, dan 9 test frontend | PASS |
| Migrasi, build image, dan endpoint baru di server | PENDING, belum di-deploy |
| Port dari switch nyata | PENDING, switch belum ada |

## Risiko dan TODO

- Belum ada halaman web untuk POP, jalur, dan maintenance; sesuai rencana dibuat di Phase 7.
- Status jalur masih `unknown` dan pesan `POP Pamah -> POP Mahadir` belum dikirim: korelasi di Phase 4, pengiriman di
  Phase 5.
- Dispatcher WhatsApp di Phase 5 wajib mempertahankan aturan maintenance yang sama.
