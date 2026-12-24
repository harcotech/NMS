# Laporan Phase 4: API Pemantauan, Alert, dan WebSocket

Tanggal: 2026-12-24. Kontraknya ada di `Docs/api.md`.

## Ringkasan

- Endpoint ringkasan dashboard, interface, metrik per bucket, alert, dan WebSocket.
- Retensi metrik `METRICS_RETENTION_DAYS` (30 hari) dijalankan worker.
- WebSocket hanya mengirim penunjuk perubahan. Tiketnya sekali pakai dan dikirim sebagai subprotocol, bukan di URL.
- Bila `LISTEN` ke database putus, API menyambung ulang dan meminta klien memuat ulang data.

## Berkas

- Baru: `crates/api/src/{alerts,monitoring,ws}.rs`, `crates/api/tests/{monitoring,ws}.rs`,
  `crates/worker/src/retention.rs`, `Docs/api.md`.
- Diubah: `crates/api/src/{lib,main,error}.rs`, `crates/shared/tests/schema.rs`.

## Hasil verifikasi

- Format dan clippy `-D warnings` bersih; 81 test lolos, termasuk `duplicates_are_rejected` yang gagal di Phase 3.
- Kecepatan query pada 2.073.600 baris metrik (database sementara, sudah dihapus):
  - 30 hari satu interface: 205 ms, lewat index
  - ringkasan dashboard: 1 ms, lewat index
  - pencarian data kedaluwarsa: sekitar 370 ms, lewat BRIN

## Risiko dan TODO

- Tiket WebSocket dan event ada di memori satu proses. Lebih dari satu proses API butuh sticky session atau
  penyimpanan bersama.
- Paling banyak 500 koneksi WebSocket per proses.
