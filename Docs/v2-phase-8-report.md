# Laporan Phase 8 (rencana v2.1)

Tanggal: 2026-12-25. Phase 7 beserta tiga keputusannya dianggap disetujui karena Owner meminta Phase 8 dikerjakan.
Dockerfile, `docker-compose.prod.yml`, Nginx, backup, dan uji menyeluruh sudah ada dari pemasangan lama. Fase ini memeriksanya
lagi, menambal yang kurang, dan menguji rantai lengkapnya. **Belum dipasang di server dan belum di-commit.**

## Masalah yang ditemukan dan diperbaiki

| Masalah | Perbaikan |
| --- | --- |
| Image memuat paket lama dengan celah yang sudah ada tambalannya: 175 temuan di frontend, 19 di API | Alpine 3.25, Nginx resmi 1.30 varian slim, `apk upgrade`, dan `deploy.sh` menarik image dasar terbaru tiap pembaruan |
| Collector membuang log bila database sedang menyala ulang lebih dari 3 detik | Penolakan karena database berhenti, menyala, atau penuh kini ditunggu |
| `APP_TIMEZONE` tidak sampai ke API, jadi web selalu memakai Asia/Jakarta | Diteruskan ke semua layanan |
| Langkah restore gagal bila collector hidup | Collector ikut dihentikan |
| Hanya collector yang punya batas RAM | Semua container dibatasi: 256 MB, PostgreSQL 512 MB, 200 proses |
| Pemeriksaan "tidak ada rahasia di log" di skrip uji bisa keliru lolos | Diperbaiki dan diulang; tetap nol temuan |
| Hanya login, refresh, dan uji SNMP yang dibatasi | Nginx membatasi `/api/` 30 permintaan per detik per alamat |

Tambahan: `deploy.sh` memperingatkan bila jam server tidak tersinkron NTP. `Docs/DEPLOYMENT.md` memuat bagian jam, cara kembali
ke versi lama, dan checklist sebelum diandalkan.

Berkas baru: `deploy/smoke/{waha.mjs,load.sh,load.mjs}`. Berkas diubah: `docker-compose.prod.yml`, `deploy.sh`,
`deploy/docker/{backend,frontend}.Dockerfile`, `deploy/docker/snmpd/snmpd.conf`, `deploy/nginx/nms.conf`,
`deploy/smoke/{run.sh,smoke.mjs,compose.yml}`, `crates/collector/src/writer.rs`, `crates/api/tests/devices.rs`,
`Docs/DEPLOYMENT.md`, `CLAUDE.md`. Tidak ada migrasi baru.

## Checklist keamanan

| Pemeriksaan | Hasil |
| --- | --- |
| Semua container non-root, `read_only`, tanpa capability, `no-new-privileges` | PASS |
| Database dan API tidak membuka port | PASS |
| Semua endpoint selain login, refresh, logout, dan health menolak tanpa login | PASS, 48 kombinasi |
| `npm audit` dan OSV untuk 322 crate | PASS, nol temuan |
| Celah paket di image NMS (OSV) | PASS, nol temuan di `api`, `worker`, `collector`, dan `frontend` |
| Image `postgres:17-alpine` | 5 temuan di `busybox` dan `krb5`, menunggu rilis image. `kadmind`, `awk`, dan `wget` yang terdampak tidak dipakai, dan container tidak punya jalan keluar |
| Rahasia `.env` lokal di berkas yang akan di-commit | PASS, nol temuan |
| Rahasia di log container | PASS |
| `unwrap`/`expect` di kode produksi, SQL rakitan | PASS, tidak ada |

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, clippy `-D warnings` | PASS |
| `cargo test --workspace`, dijalankan per kelompok | PASS, 134 test |
| Build, lint, dan 12 test frontend | PASS |
| Stack lengkap: dua switch simulasi putus dan tersambung, trap v3 dan v2c, verifikasi SNMP, browser, gateway WhatsApp tiruan | PASS |
| Database mati lalu hidup | PASS, 20 dari 20 log tersimpan dan jalur putus tetap dikabarkan |
| Naik dari migrasi 6 (versi di server) ke 15 | PASS, 480.000 sampel, 20 perangkat, 40 alert utuh, 1,6 detik |
| Pencarian pada 1.000.000 log, database 457 MB, 2 inti CPU | PASS, paling lama 35 ms |
| Banjir syslog sekitar 5.000 per detik selama 30 detik, 2 inti CPU | PASS, CPU collector sekitar 11% dari satu inti, disimpan 200 log per detik |
| Jalur putus saat banjir log, sampai WhatsApp tiruan | PASS dua kali, 2,1 dan 3,8 detik termasuk jeda perintah simulator |
| `deploy.sh` yang diubah, di server Ubuntu | PENDING, baru lolos ShellCheck dan uji perintah penarikan image |
| Pesan ke grup WhatsApp asli (sisa Gate 5) | PENDING, isian `.env` masih kosong |
| Switch, redaman, dan VPN asli | PENDING |

Uji beban berjalan di komputer pengembang yang CPU-nya lebih cepat daripada VPS, jadi angkanya batas optimis.

## Keputusan yang perlu ditinjau

1. **`deploy.sh` selalu menarik image dasar terbaru.** Tambalan keamanan masuk tanpa mengubah kode, tetapi build bisa lebih lama dan
   PostgreSQL bisa mulai ulang saat pembaruan.
2. **Batas RAM tiap container.** Kalau terlampaui, container NMS itu yang dihentikan, bukan aplikasi lain di server.
3. **Kembali ke versi lama dilakukan manual**, memakai backup sebelum pembaruan.

## Risiko dan TODO

- **Nginx milik server** (Ubuntu 22.04) menghadap internet dan tidak ikut diperbarui oleh `deploy.sh`. Perbarui lewat `apt`.
- **Backup harian ikut memuat log**, jadi ukurannya membesar. Belum ada salinan otomatis ke luar server.
- **NMS tidak bisa mengabarkan kalau servernya sendiri mati.** Pemantau dari luar ada di daftar lanjutan rencana.

## Rekomendasi

**GO** untuk dipasang di server. **NO-GO** untuk diandalkan sampai checklist di `Docs/DEPLOYMENT.md` bagian 4 selesai, terutama uji
switch asli dan grup WhatsApp asli.
