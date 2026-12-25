# Laporan Phase 6 (rencana v2.1)

Tanggal: 2026-12-25. Reviewer menyetujui Phase 1 sampai 5 dengan enam catatan; semuanya dikerjakan dan diverifikasi
sebelum Phase 6 dimulai.

## Perbaikan temuan review

| No | Perbaikan |
| --- | --- |
| 1 | Ringkasan trap dipotong setelah semua varbind dibaca (2000 byte), dan `Intake::log()` membatasi isi log 8192 byte. Diuji dengan varbind 9300 byte, juga sebagai paket UDP utuh: log lain di kelompoknya tetap tersimpan |
| 2 | Pesan yang ditolak gateway (4xx selain 408 dan 429) langsung `dead` dan diteruskan ke kanal cadangan, tanpa menahan pesan berikutnya. Bila gabungan beberapa pesan ditolak, pesannya dicoba satu per satu |
| 3 | `session` hanya menerima huruf, angka, `_`, dan `-`, lewat API maupun `.env` |
| 4 | Token dan API key dihapus dari error gateway sebelum disimpan. Alamat 169.254.x.x ditolak, termasuk bentuk desimal, heksadesimal, dan IPv6; IP LAN dan VPN tetap boleh |
| 5 | Pesan WebSocket yang rusak dianggap event terlewat, jadi halaman memuat ulang datanya |
| 6 | Yang dipertahankan `scripts/snmp-spike`: lokasinya sesuai rencana, dan mencakup trap serta redaman. `crates/snmp-spike` dihapus bersama dependensi `snmp2`; kodenya masih ada di commit `eb6b9fc` |

**Penyimpangan kecil di nomor 2:** WAHA juga menjawab 4xx saat sesi WhatsApp keluar atau API key salah, padahal pesannya tidak
salah. Karena itu keadaan gateway diperiksa dulu. Bila gateway tidak siap, pesan tetap menunggu seperti sebelumnya;
kalau langsung `dead`, semua pesan selama sesi keluar akan hilang dari grup.

## Perubahan Phase 6

- **`GET /links/{id}/events`:** riwayat status jalur.
- **`GET /interfaces/{id}/optics`:** keadaan SFP terakhir dan tren redaman. Daftar port juga memuat redaman dan `is_sfp`.
- **`GET /logs`:** log semua perangkat, dengan filter perangkat, POP, tingkat, waktu, dan pencarian teks.
- **`GET /dashboard/summary`:** ditambah status POP, jumlah jalur, peringatan redaman, dan keadaan NMS sendiri. Worker kini
  mencatat tanda hidupnya di `system_heartbeats`.
- **WebSocket:** klien memilih topik `dashboard`, `links`, `alerts`, dan `logs`. Log tidak dikirim kecuali diminta, paling
  sering sekali per detik. Tiap koneksi dibatasi 50 event per detik; kelebihannya diganti satu `resync`.
- **Migrasi `0015_log_search.sql`:** indeks pencarian teks log (`pg_trgm`) dan indeks waktu alert.

`alerts` dan `interfaces/{id}/metrics` sudah memenuhi rencana sejak fase sebelumnya. Kontraknya ada di `Docs/api.md`.

Berkas baru: `crates/api/src/{cursor,feed,logs,optics}.rs`, `crates/api/tests/logs.rs`, `migrations/0015_log_search.sql`.
Berkas diubah: `crates/api/src/{lib,links,monitoring,notifications,ws}.rs`, `crates/api/tests/{monitoring,notifications,ws}.rs`,
`crates/shared/{Cargo.toml,src/channels.rs,src/config.rs,src/snmp/trap.rs}`, `crates/collector/{src/intake.rs,tests/collector.rs}`,
`crates/worker/src/{gateway,notify,scheduler}.rs`, `crates/worker/tests/{notify,worker}.rs`,
`frontend/src/lib/{live.ts,lib.test.ts}`, `deploy/smoke/{run.sh,smoke.mjs}`, `deploy/docker/snmpd/snmpd.conf`, `Cargo.{toml,lock}`,
`scripts/snmp-spike/README.md`, `Docs/{api,PHASE0_SNMP_EVALUATION}.md`, `CLAUDE.md`.
Berkas dihapus: `crates/snmp-spike/`.

## Keputusan yang perlu ditinjau

1. **Log memakai `cursor`, tanpa jumlah total.** Menghitung total berarti membaca semua log yang cocok.
2. **Pencarian log dibatasi:** bawaan 24 jam, rentang paling lama 92 hari, minimal 3 huruf, dan dihentikan setelah 5 detik.
3. **Semua peran, termasuk viewer, bisa membaca log perangkat.** Log bisa memuat username dan alamat IP.
4. **WebSocket hanya memberi tahu ada log baru**, isinya diambil lewat `GET /logs`. Hak akses dan filter tetap berlaku.

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, clippy `-D warnings` | PASS |
| `cargo test --workspace` | PASS, 132 test: 142 dikurangi 26 test spike yang dihapus, ditambah 16 baru |
| Build, lint, dan 10 test frontend | PASS |
| Gate 6: delapan bentuk filter log memakai indeks | PASS, 60.000 log, paling lama 2,8 ms di komputer lokal |
| Gate 6: 500 event log beruntun | PASS, dashboard tidak menerima satu pun, halaman log menerima satu |
| Gate 6: 1000 event jalur per detik selama 10 detik | PASS, dibatasi 50 per detik dan dua `resync` |
| Retensi: metrik, redaman, riwayat jalur, dan notifikasi | PASS, hanya yang lewat 30 hari terhapus |
| Retensi: partisi `device_logs` | PASS, test Phase 1 |
| `deploy/smoke/run.sh`: stack produksi lengkap | PASS, termasuk pencarian log dan status sistem |
| Pesan ke grup WhatsApp asli (sisa Gate 5) | PENDING, isian `.env` masih kosong |
| Pencarian pada jutaan log di server 2 GB | PENDING |
| Switch asli | PENDING, switch belum ada |

Test dijalankan per kelompok crate. Uji badai log sempat gagal sekali ketika tiga kelompok berjalan bersamaan. Sendirian
lolos 3 dari 3 kali, dan lolos lagi di pengujian terakhir; penyebabnya diduga beban CPU, belum dibuktikan.

## Risiko dan TODO

- **Indeks pencarian menambah ukuran database** dan beban tulis log. Besarnya di server belum diukur.
- **Batas redaman masih diisi lewat SQL.** Belum ada endpoint-nya, dan tidak tercantum di cakupan Phase 6.
- **Nama host gateway yang diarahkan DNS ke 169.254.x.x tidak terdeteksi**; yang diperiksa hanya alamat yang ditulis.
- **Kalau collector dimatikan permanen**, log lama tidak dibuang sampai collector dijalankan lagi.
- **Tampilan belum berubah.** Halaman jalur, redaman, dan log dibuat di Phase 7.

## Rekomendasi

**GO** ke Phase 7, setelah keputusan di atas ditinjau. Belum untuk diandalkan di produksi sebelum lolos ke switch asli.
