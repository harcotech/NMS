# Laporan Phase 4 (rencana v2.1)

Tanggal: 2026-12-25. Owner meminta Phase 4 dikerjakan setelah laporan Phase 3, jadi Gate 3 beserta empat keputusannya
dianggap disetujui.

## Perubahan

- **Verifikasi seketika:** laporan port dari trap atau syslog langsung diperiksa ulang ke kedua switch di ujung jalur.
  Laporan yang tidak cocok dibaca ulang setelah 1 dan 3 detik. Pemeriksaan berkala tiap 5 detik menangkap perubahan yang
  ditemukan polling atau event yang terlewat.
- **Status jalur:** `up`, `down`, `degraded`, `unknown`, dengan riwayat di `network_link_events` dan event WebSocket
  `link_status`. Satu gangguan hanya menghasilkan satu alert, dari awal putus sampai kedua sisi pulih.
- **Flapping:** lebih dari 5 perubahan dalam 5 menit menahan pesan UP/DOWN sampai jalur tenang selama 5 menit.
- **Redaman SFP:** dibaca tiap 5 menit. Adapter: MikroTik, Cisco, dan generik `ENTITY-SENSOR-MIB`. Alert `optical_power`
  menurut batas tiap port, dengan jarak pulih 1 dB.
- **Antrean pesan:** ditulis ke `notification_outbox` dalam transaksi yang sama dengan alert.
- **Port yang hilang dari switch** kini tercatat `notPresent`, tidak lagi tetap tampak up.
- **Migrasi `0013_link_monitoring.sql`:** waktu baca status port dan riwayat jalur.

Berkas baru: `crates/worker/src/{correlate,verify,outbox}.rs`, `crates/worker/tests/{links.rs,common/mod.rs}`,
`crates/shared/src/snmp/optics.rs`, `migrations/0013_link_monitoring.sql`.
Berkas diubah: `crates/shared/src/{snmp,events}.rs`, `crates/worker/src/{lib,main,notify,poll,retention,rules,scheduler,store}.rs`,
`crates/worker/tests/{notify,worker}.rs`, `frontend/src/lib/{live,lib.test}.ts`, `Docs/{api,DEPLOYMENT}.md`, `CLAUDE.md`.

## Keputusan yang perlu ditinjau

1. **Satu sisi putus dan sisi lain tidak terjangkau dianggap `DOWN`.**
2. **Satu sisi putus ditunggu 1 detik** sebelum dinyatakan `DEGRADED`, supaya laporan sisi lain sempat menyusul.
3. **Alert jalur bertingkat `critical`**, jadi sudah ikut terkirim lewat notifikasi WAHA yang ada bila `WAHA_URL` diisi:
   diperiksa tiap 10 detik dan memakai format pesan lama. Format lengkap dengan kedua sisi dikirim mulai Phase 5.
4. **Batas redaman kosong secara bawaan**, jadi belum ada alert redaman sampai diisi per port. Sampai ada halamannya,
   pengisian lewat SQL (`Docs/DEPLOYMENT.md`).

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, clippy `-D warnings` | PASS |
| `cargo test --workspace` | PASS, 136 test |
| Build, lint, dan 9 test frontend | PASS |
| Gate 4: kedua sisi down, satu pesan `DOWN` dengan waktu laporan | PASS, status berubah 0,1 detik setelah laporan |
| Gate 4: satu sisi down menjadi `DEGRADED`, lalu `DOWN` bila sisi lain menyusul | PASS |
| Gate 4: kedua sisi up, satu pesan `UP` dengan durasi | PASS |
| Gate 4: flapping ditahan, satu pesan flapping | PASS |
| Gate 4: maintenance jalur atau salah satu switch menahan pesan | PASS |
| Gate 4: switch B tidak terjangkau | PASS, 0,45 detik di uji ini |
| Laporan palsu tidak mengubah status | PASS |
| Polling lama tidak menimpa hasil verifikasi | PASS |
| Alert redaman: peringatan, kritis, pulih, dan SFP dicabut (nilai tiruan MikroTik) | PASS |
| `deploy/smoke/run.sh`: stack produksi lengkap | PASS, termasuk trap v3 sampai browser, backup, dan restore |
| Port dan redaman dari switch asli | PENDING, switch belum ada |
| Jalur asli lewat VPN | PENDING |

Pengujian memakai agen SNMP tiruan di komputer lokal. Angka waktunya tidak mewakili jaringan sebenarnya.

## Risiko dan TODO

- **Merek dan model switch serta SFP belum diketahui.** Adapter dibuat dari MIB, belum dari perangkat Owner.
- **Tanpa collector dan VPN**, putusnya jalur baru diketahui pada polling berikutnya, bukan seketika.
- **Switch yang mati total tanpa trap:** jalurnya `unknown` bila sisi lain tetap `up`. Alert perangkat mati tetap ada.
- **RX di pesan gangguan adalah bacaan terakhir**, bisa sampai 5 menit sebelum putus; jamnya selalu dicantumkan.
- `notification_outbox` belum punya pengirim. Jangan mengisi `notification_channels` sebelum Phase 5.
- Halaman jalur, redaman, dan batasnya belum ada; dibuat di fase berikutnya.
