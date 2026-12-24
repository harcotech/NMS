# Laporan Phase 7: Peta Jalan Setelah MVP

Tanggal: 2026-12-24. Rencana meminta urutan fase ini mengikuti kebutuhan operasional nyata. Yang dikerjakan sekarang
hanya bagian yang bisa dibuat dan diuji penuh tanpa perangkat atau akun luar.

| Bagian | Status | Yang dibutuhkan |
| --- | --- | --- |
| Laporan ketersediaan dan CSV | Selesai | |
| Laporan PDF | Belum | Konfirmasi apakah CSV sudah cukup |
| Notifikasi WhatsApp lewat WAHA | Selesai, belum dicoba ke server WAHA asli | Alamat server, API key, dan tujuan di `.env` |
| Notifikasi Webhook, Telegram, Email | Belum | Hanya bila diperlukan |
| CPU dan memori per vendor | Belum | Merek dan model switch, serta perangkat untuk uji |
| Topologi LLDP/CDP | Belum | Minimal dua switch yang saling terhubung |
| Redis untuk banyak proses | Belum | Hanya perlu bila satu API dan satu worker tidak cukup |

OID CPU dan memori berbeda di tiap merek. Menulisnya tanpa perangkat akan menghasilkan angka yang tidak bisa dipastikan
benar, jadi tidak dikerjakan. Kolomnya sudah ada di database.

## Laporan ketersediaan

- `GET /api/v1/reports/availability` dan halaman Laporan: persentase polling yang dijawab, jumlah gangguan, dan rata-rata
  respons. Periodenya 24 jam, 7 hari, bulan ini, dan bulan lalu.
- CSV aman dibuka di Excel: teks yang diawali karakter rumus dinetralkan.
- Berkas: `crates/api/src/reports.rs`, `frontend/src/pages/reports.tsx`, `frontend/src/lib/csv.ts`.
- Diuji lewat test API (persentase, gangguan, perangkat tanpa data, rentang salah, tanpa login), test CSV, dan browser.
  Tombol unduh CSV-nya sendiri belum diklik di browser.

## Notifikasi WhatsApp

- Owner memilih server miliknya sendiri. Worker mengirim ke `POST /api/sendText` milik WAHA.
- Yang dikirim: alert tingkat kritis dan pesan saat selesai; tingkatnya diatur `WAHA_MIN_SEVERITY`.
- Tabel `alert_notifications` (migrasi 0006) mencatat yang sudah terkirim per tujuan. Pesan bisa dobel bila jawaban WAHA
  hilang setelah pesan diterima.
- Dependensi baru di worker: `reqwest` dengan TLS bawaan sistem (Schannel di Windows, OpenSSL di Linux), karena
  `rustls` butuh compiler C yang tidak ada di komputer pengembangan.
- Berkas: `crates/worker/src/notify.rs`, `crates/worker/tests/notify.rs`, `crates/shared/src/config.rs`.

## Batasan

- Laporan dihitung dari sampel yang masih disimpan. Dengan masa simpan 30 hari, laporan bulan lalu tidak lengkap; naikkan
  `METRICS_RETENTION_DAYS` ke minimal 62 bila laporan bulanan dipakai. Kolom "Data sejak" menunjukkan cakupannya.
- Persentase dihitung per polling, bukan per detik. Mengubah interval di tengah periode menggeser bobotnya.
