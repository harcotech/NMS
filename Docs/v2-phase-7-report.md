# Laporan Phase 7 (rencana v2.1)

Tanggal: 2026-12-25. Phase 6 beserta tiga keputusannya dianggap disetujui karena Owner meminta Phase 7 dikerjakan.

## Perubahan

- **Dashboard:** papan jalur antar-POP, status POP, keadaan NMS (worker, trap, syslog, gateway), kejadian langsung, dan
  kartu jalur serta redaman.
- **Jalur (`/links`):** daftar, formulir pemetaan dua port, kedua sisi berdampingan, riwayat status dengan lamanya, dan
  maintenance.
- **Redaman (`/optics`) dan halaman perangkat:** panel SFP, tren RX/TX, dan pengaturan batas peringatan serta kritis.
- **Log (`/logs`):** log semua perangkat tampil langsung, dengan jeda, gulir otomatis, log lama, dan filter POP, perangkat,
  tingkat, waktu, serta isi.
- **Notifikasi (`/notifications`):** kanal, uji kirim dengan konfirmasi, riwayat pengiriman, dan kirim ulang.
- **POP (`/pops`)**, serta pilihan POP dan maintenance di perangkat.
- **Jam** memakai `APP_TIMEZONE` dari server, bukan jam browser.

Tambahan API di luar daftar endpoint rencana, karena halaman redaman membutuhkannya:

- `PATCH /interfaces/{id}/optics`: batas redaman per port (operator).
- `GET /optics`: semua port ber-SFP, yang bermasalah lebih dulu.
- `GET /dashboard/summary` memuat `timezone`.

Berkas baru: `frontend/src/components/{channel-dialog,form-dialog,link-dialog,link-side,maintenance,noc,optics-card,pop-filter,series-card}.tsx`,
`frontend/src/pages/{link,links,logs,notifications,optics,pops}.tsx`, `frontend/src/lib/{links,now}.ts`.
Berkas diubah: `frontend/src/App.tsx`, `frontend/src/components/{device-dialog,fields,layout,status,traffic-chart}.tsx`,
`frontend/src/pages/{dashboard,device}.tsx`, `frontend/src/lib/{api,device-form,format,lib.test,live,series,summary}.ts`,
`crates/api/src/{lib,main,monitoring,optics}.rs`, `crates/api/tests/{common/mod,monitoring}.rs`, `crates/shared/src/timezone.rs`,
`Docs/{api,DEPLOYMENT}.md`, `CLAUDE.md`. Tidak ada migrasi baru.

## Keputusan yang perlu ditinjau

1. **Operator boleh mengatur batas redaman.** POP dan jalur tetap hanya admin.
2. **Batas baru dipakai alert saat redaman dibaca berikutnya**, paling lama sekitar 5 menit.
3. **Menggulir log ke atas otomatis menjeda tampilan.** Log baru tetap disimpan dan tampil setelah dilanjutkan.
4. **Halaman Notifikasi hanya untuk operator dan admin**, karena memuat tujuan pesan.

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, clippy `-D warnings` | PASS |
| `cargo test --workspace` | PASS, 133 test (1 baru), lihat catatan |
| `tsc`, lint, build, dan 12 test frontend (2 baru) | PASS |
| Gate 7: jalur berubah di dashboard tanpa memuat ulang | PASS, tiga kali, sekitar 0,2 detik sejak tersimpan di database |
| Gate 7: syslog tampil di halaman log tanpa memuat ulang | PASS, 150 log; jeda, lanjut, dan log lama benar |
| Batas redaman, tambah dan hapus jalur, maintenance, pesan galat | PASS di browser |
| Mode terang, gelap, dan lebar HP 375 px | PASS, tanpa gulir menyamping |
| `deploy/smoke/run.sh`: stack produksi lengkap | PASS |
| Rantai penuh switch, trap, verifikasi, sampai browser | PENDING, tiap bagian diuji terpisah |
| Uji kirim dan kirim ulang dari halaman Notifikasi | PENDING, tidak ditekan karena tidak ada gateway uji |
| Pesan ke grup WhatsApp asli (sisa Gate 5) | PENDING, isian `.env` masih kosong |
| Switch dan redaman asli | PENDING, switch belum ada |

Uji browser memakai data simulasi di database sementara yang sudah dihapus. Status jalur diubah langsung di database beserta
event-nya; log dikirim sebagai syslog UDP ke collector.

**Catatan test:** `both_sides_down_sends_one_message_each_way` dan `one_side_down_is_degraded_then_worsens` gagal sekali saat
test API dan worker berjalan bersamaan: status benar, tetapi datang dalam 3,1 dan 3,6 detik (batas 1 dan 3 detik). Sendirian
lolos 5 dari 5 kali, 0,12 sampai 0,27 detik untuk kedua sisi putus, lalu seluruh kelompok worker lolos. Diduga beban
komputer, belum dibuktikan. Kode worker tidak berubah di fase ini.

## Risiko dan TODO

- **Saat server sangat sibuk, deteksi jalur mungkin melambat** seperti di catatan test. Perlu diukur di server 2 GB pada Phase 8.
- **Halaman Laporan masih memakai jam browser** untuk rentang tanggal dan CSV.
- **Bundel utama 623 kB** (198 kB terkompresi), di atas saran Vite 500 kB. Hanya memengaruhi pembukaan pertama.

## Rekomendasi

**GO** ke Phase 8, setelah keputusan di atas ditinjau. Belum untuk diandalkan di produksi sebelum lolos ke switch asli.
