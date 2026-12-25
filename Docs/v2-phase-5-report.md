# Laporan Phase 5 (rencana v2.1)

Tanggal: 2026-12-25. Owner meminta Phase 5 dikerjakan setelah laporan Phase 4, jadi Gate 4 beserta empat keputusannya
dianggap disetujui.

## Perubahan

- **Pengirim antrean:** semua pesan kini lewat `notification_outbox` dan dikirim begitu alert tersimpan, tidak lagi menunggu
  pemeriksaan tiap 10 detik. Pesan jalur memuat kedua sisi, waktu `HH:mm:ss WIB`, dan durasi gangguan.
- **Gateway:** trait `Provider` dengan WAHA dan Telegram. Telegram menjadi cadangan setelah WhatsApp gagal dua kali.
- **Gagal kirim:** diulang dengan jeda 5 sampai 60 detik, 1.440 kali (kira-kira sehari), lalu `dead`. Urutan pesan dijaga.
- **Batas laju:** jeda 3 detik per grup; pesan yang masuk selama jeda digabung. Pesan pertama tidak menunggu.
- **API:** kelola kanal, pesan uji, riwayat pengiriman, dan kirim ulang. Token dan alamat gateway terenkripsi AES-256-GCM
  dan tidak pernah dikembalikan.
- **Keadaan gateway:** diperiksa tiap menit. Dashboard menampilkan peringatan bila gateway tidak siap atau pesan gagal.
- **Pengaturan `.env`:** `WA_*` dan `TELEGRAM_*`. Nama lama `WAHA_*` masih dibaca.
- **Migrasi `0014_notification_dispatch.sql`:** penanda kanal dari `.env` dan keadaan gateway.

Berkas baru: `crates/shared/src/channels.rs`, `crates/worker/src/gateway.rs`, `crates/api/src/notifications.rs`,
`crates/api/tests/notifications.rs`, `migrations/0014_notification_dispatch.sql`.
Berkas diubah: `crates/worker/src/{notify,main,lib,outbox,correlate,retention}.rs`, `crates/worker/tests/notify.rs`,
`crates/shared/src/{config,events,lib}.rs`, `crates/api/src/{lib,error,monitoring}.rs`,
`frontend/src/{pages/dashboard.tsx,lib/api.ts,lib/live.ts,lib/lib.test.ts}`, `docker-compose.prod.yml`, `deploy.sh`,
`.env.example`, `Docs/{api,DEPLOYMENT}.md`, `CLAUDE.md`.

## Keputusan yang perlu ditinjau

1. **Kanal dari `.env` hanya diubah lewat `.env`.** Kanal lain dikelola lewat API; halamannya dibuat di Phase 7.
2. **Alert port yang menjadi bagian jalur tidak dikirim terpisah**, karena sudah ada di pesan jalurnya. Tidak berlaku untuk
   jalur dengan mode `both_down_only`.
3. **Pesan menyerah setelah kira-kira sehari gagal terus**, tetapi tetap tersimpan dan bisa dikirim ulang.
4. **Mematikan kanal membatalkan pesannya yang masih antre**, supaya tidak terkirim mendadak saat dinyalakan lagi.

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, clippy `-D warnings` | PASS |
| `cargo test --workspace` | PASS, 142 test |
| Build, lint, dan 9 test frontend | PASS |
| Gate 5: status jalur `down` sampai pesan diterima gateway | PASS, 0,03 detik di komputer lokal |
| Gate 5: gateway mati selama tiga perubahan status, lalu hidup | PASS, ketiganya terkirim berurutan 5,7 detik kemudian |
| Cadangan Telegram, dan kabar pulih ke kedua kanal | PASS |
| Token tidak muncul di error, riwayat, atau response | PASS |
| Pesan yang sudah dikirim versi lama tidak dikirim ulang | PASS |
| `deploy/smoke/run.sh`: stack produksi lengkap | PASS |
| Pesan ke grup WhatsApp asli lewat WAHA milik Owner | PENDING, alamat dan ID grup belum diisi |
| Peringatan di dashboard dilihat di browser | PENDING, baru lolos build dan lint |

Gateway pengujian adalah tiruan WAHA dan Telegram di komputer lokal.

## Risiko dan TODO

- **Gate 5 belum lengkap** sampai pesan uji masuk ke grup WhatsApp asli.
- **Pesan bisa terkirim dobel** bila gateway menerima pesan tetapi jawabannya hilang. Ini dipilih daripada pesan hilang.
- **WAHA jalur tidak resmi**; nomornya bisa diblokir WhatsApp. Pakai nomor khusus.
- Evolution API, Fonnte, dan Wablas belum didukung.
- Tabel `alert_notifications` hanya dipakai untuk peralihan dan bisa dihapus setelah server diperbarui.
