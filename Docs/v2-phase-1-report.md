# Laporan Phase 1 (rencana v2.1)

Tanggal: 2026-12-25. Gate 0 disetujui Owner pada tanggal yang sama, dengan `async-snmp` GO sementara.
Phase 1 dikerjakan sebagai tambahan di atas aplikasi yang sudah berjalan. Migrasi `0001`-`0006` tidak diubah.

## Perubahan

- **Migrasi `0007`-`0011`:** POP, jalur antar-switch, SFP dan riwayat redaman, kanal dan antrean notifikasi, log
  perangkat, dan status komponen NMS.
- **`nms-shared`:** `timezone.rs`, `CollectorConfig`, dan `db::maintain_device_logs`. `SecretCipher` yang ada dipakai
  juga untuk token notifikasi.
- **`crates/collector`:** memeriksa konfigurasi dan database, menyiapkan partisi log, lalu berhenti. Belum menerima
  trap atau syslog (Phase 3), jadi belum dipasang di Docker maupun `deploy.sh`.
- Dependensi baru: `jiff` (zona waktu, data tertanam) dan `ipnet` (CIDR).

## Keputusan yang perlu ditinjau

1. **`notify_mode` bawaan `any_side_down`.** Bila jalur ke POP putus, sisi seberang sering tidak terjangkau, sehingga
   `both_down_only` bisa tidak pernah terpenuhi. Bisa diubah per jalur.
2. **Satu port hanya boleh di satu jalur**, juga bila posisinya di sisi sebaliknya. Dijaga trigger dengan kunci.
3. **Menghapus perangkat ikut menghapus jalurnya**; alert lamanya tetap ada kecuali milik perangkat itu.
4. **POP yang masih punya perangkat tidak bisa dihapus.**
5. **Log dipartisi per hari UTC**, retensi bawaan 14 hari. Hari retensi berganti pukul 07.00 WIB. Tanpa partisi, INSERT
   gagal; `maintain_device_logs` wajib dipanggil saat start dan tiap hari (dikerjakan bersama collector di Phase 3).
6. **`dedup_key` ditambahkan ke `notification_outbox`** di luar daftar kolom rencana, supaya satu kejadian tidak
   terkirim dua kali.
7. **Collector menolak start tanpa `COLLECTOR_ALLOWED_CIDRS`.**

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, `clippy -D warnings` | PASS |
| `cargo test --workspace` | PASS, 102 test |
| Migrasi dari database kosong | PASS |
| Migrasi dari versi `0006` berisi data (test dan salinan database lokal), lalu diulang | PASS |
| Constraint jalur, termasuk dua transaksi bersamaan | PASS |
| Partisi log dibuat, diulang, dan dibuang tepat di batas retensi | PASS |
| Enkripsi token (dan kolom alamat gateway) bolak-balik lewat database | PASS |
| Collector: tanpa CIDR ditolak; dengan CIDR membuat 8 partisi | PASS |
| OSV, 339 paket | 0 temuan |
| Migrasi di database server | PENDING, belum di-deploy |
| Build image produksi dengan crate baru | PENDING |

`GET /api/v1/health` dan `docker-compose.yml` sudah ada dari rencana lama dan tidak berubah.

## Risiko dan TODO

- Notifikasi WhatsApp sekarang masih memakai `WAHA_*` dan `alert_notifications`. Phase 5 memindahkannya ke
  `notification_outbox`; keduanya tidak boleh aktif bersamaan.
- Merek dan model switch belum diketahui (menentukan adapter redaman di Phase 4).
