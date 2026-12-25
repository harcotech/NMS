# Laporan Phase 3 (rencana v2.1)

Tanggal: 2026-12-25. Owner meminta Phase 3 dikerjakan setelah laporan Phase 2, jadi Gate 2 beserta empat keputusannya
dianggap disetujui.

## Perubahan

- **Trap:** v2c dan v3, termasuk inform. Hanya dari alamat perangkat terdaftar dengan kredensial SNMP perangkat itu.
- **Syslog:** UDP dan TCP, RFC 3164, RFC 5424, dan variasi Cisco, Huawei, Juniper, serta MikroTik. Format yang tidak
  dikenal disimpan utuh.
- **Event port:** `linkDown`/`linkUp` dari trap atau syslog langsung menjadi `link_event` di WebSocket.
- **Pelindung banjir log:** batas per perangkat per detik, antrean terbatas, tulis berkelompok (500 log atau 200 ms), dan
  satu alert `log_storm` yang selesai sendiri. Error dan event port punya jatah terpisah.
- **Operasional:** tanda hidup di `system_heartbeats`, partisi log dirawat tiap 6 jam, container dibatasi 256 MB.
- **Migrasi `0012_snmp_engine.sql`:** identitas SNMPv3 collector.

Berkas baru: `crates/collector/src/{lib,service,intake,directory,limit,syslog,frame,link,writer}.rs`,
`crates/collector/tests/collector.rs`, `crates/shared/src/snmp/trap.rs`, `migrations/0012_snmp_engine.sql`.
Berkas diubah: `crates/collector/{Cargo.toml,src/main.rs}`, `Cargo.lock`, `crates/shared/src/{config,events,snmp,timezone}.rs`,
`docker-compose.prod.yml`, `deploy.sh`, `deploy/docker/`, `deploy/smoke/`, `frontend/src/lib/{live,lib.test}.ts`,
`.env.example`, `Docs/{api,DEPLOYMENT}.md`, `CLAUDE.md`.

## Keputusan yang perlu ditinjau

1. **Collector mati secara bawaan** dan hanya mendengarkan di `127.0.0.1` sampai alamat VPN diisi.
2. **Trap dan syslog tidak mengubah status port.** Keduanya bisa palsu atau hilang; verifikasi dibuat di Phase 4.
3. **Syslog dari alamat yang diizinkan tetapi belum terdaftar tetap disimpan** tanpa nama perangkat, dengan satu jatah laju
   bersama.
4. **Trap yang lebih lemah dari pengaturan perangkat ditolak**, misalnya tanpa enkripsi padahal diatur `authPriv`.

## Verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check`, clippy `-D warnings` | PASS |
| `cargo test --workspace` | PASS, 120 test |
| Build, lint, dan 9 test frontend | PASS |
| Gate 3: trap v2c sampai event | PASS, 4-8 ms di komputer lokal (batas 1 detik) |
| Gate 3: banjir log | PASS, sekitar 183.000 pesan dalam 4 detik, 200 disimpan (batas uji 50 per detik) |
| Event perangkat lain selama banjir | PASS, 0,11 detik, sudah termasuk 0,1 detik pengiriman ulang di uji |
| Trap v3 dengan password salah atau tanpa enkripsi ditolak | PASS |
| Alert `log_storm` dibuat untuk perangkat yang benar, lalu selesai | PASS |
| `deploy/smoke/run.sh`: build semua image, trap v3 dan syslog dari net-snmp sampai ke browser, backup, restore | PASS |
| Tanpa profil `collector`, service yang berjalan sama seperti sebelumnya | PASS |
| Pemakaian CPU saat banjir log | PENDING, tidak diukur; hanya jumlah baris yang ditulis yang diperiksa |
| Perilaku saat database mati | PENDING, belum diuji |
| Trap dan syslog dari switch asli | PENDING, switch belum ada |
| IP pengirim di server Ubuntu, lewat VPN | PENDING |

## Risiko dan TODO

- **IP pengirim di server Ubuntu belum terbukti.** Bila Docker atau router melakukan NAT, kiriman tidak dikenali.
- **Pola syslog dibuat dari format yang umum dikenal**, bukan dari log switch milik Owner.
- **Beberapa perangkat dengan username SNMPv3 sama tetapi password berbeda:** hanya satu password yang diterima. Collector
  mencatat error. Pakai username berbeda.
- **Log ikut backup harian**, jadi ukuran backup akan naik setelah semua switch mengirim log.
- Log yang masih di antrean hilang bila proses mati paksa. Bila database mati, antrean 5.000 log penuh lalu log baru dibuang
  dan dihitung.
- Halaman log dan status jalur belum ada; sesuai rencana dibuat di fase berikutnya.
