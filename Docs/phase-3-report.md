# Laporan Phase 3: Worker Polling SNMP

Tanggal: 2026-12-24. Dikerjakan tanpa berhenti di gate atas permintaan owner ("langsung semua phase").

## Ringkasan

- Penjadwal memuat daftar perangkat tiap 5 detik dan menjalankan paling banyak `SNMP_MAX_CONCURRENCY` polling
  sekaligus. Pembatasnya jumlah task yang berjalan, bukan `Semaphore`; hasilnya sama dan tidak ada task yang menganggur.
- Grup `system`, `ifTable`, dan `ifXTable`; counter 64-bit diutamakan, 32-bit bila perangkat tidak punya.
- `rx_bps`/`tx_bps` dikosongkan saat reboot, counter turun, atau lebar counter berubah.
- Perangkat menjadi `down` setelah 3 kegagalan berturut-turut dan `up` setelah 1 keberhasilan.
- Empat aturan alert bawaan (migrasi 0005): perangkat down, link down, utilisasi 80%, dan 60 error per menit.
- Perubahan dikirim lewat `NOTIFY nms_events`; isinya hanya penunjuk, bukan data.

## Keputusan desain

- Alert link hanya muncul bila port tadinya `up`, supaya port kosong tidak menimbulkan alert.
- Alert utilisasi dan error baru selesai di bawah 90% ambang, supaya tidak bolak-balik.
- Perangkat yang dinonaktifkan kembali berstatus `unknown` dan alert-nya diselesaikan.
- Kegagalan di sisi sistem (misalnya dekripsi) dicatat sebagai error dan tidak dihitung sebagai perangkat down.
- Pembacaan sebelumnya hanya di memori, jadi sampel pertama setelah worker dimulai tidak punya bps.

## Berkas

- Baru: `crates/worker/src/{lib,poll,rate,rules,scheduler,store}.rs`, `crates/worker/tests/worker.rs`,
  `crates/shared/src/{credentials,events}.rs`, `migrations/0005_default_alert_rules.sql`.
- Diubah: `crates/shared/src/{config,error,lib,snmp}.rs`, `crates/shared/tests/schema.rs`,
  `crates/worker/src/main.rs`, `crates/api/src/{credentials,devices}.rs`.

## Hasil verifikasi

- `cargo fmt --check` dan clippy `-D warnings`: lolos.
- Test workspace: 74 lolos, 1 gagal. Yang gagal adalah `duplicates_are_rejected`, karena test itu menyisipkan aturan
  global yang kini sudah ada dari migrasi 0005. Testnya disesuaikan; hasil ulangnya ada di laporan Phase 4.
- Uji langsung terhadap net-snmp lewat SNMPv3 SHA-256/AES-128, interval 10 detik, timeout 1 detik tanpa ulang:

```text
mulai  up SW-NETSNMP setelah 5.2s
mati   down setelah 27.5s | device_down open
hidup  up setelah 7.9s    | device_down resolved
```

- Password SNMP tidak ditemukan di log level debug.

## Risiko dan TODO

- **Belum pernah diuji ke switch nyata.**
- Bila perangkat menomori ulang ifIndex setelah reboot, riwayat lama menempel ke port yang salah.
- Jalankan hanya satu worker. Dua worker akan mencatat sampel dobel.
- Berhenti karena SIGTERM belum diuji di Windows; diuji di container pada Phase 6.
