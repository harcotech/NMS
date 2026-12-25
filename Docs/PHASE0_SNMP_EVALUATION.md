# Evaluasi SNMP Phase 0 (rencana v2.1)

Tanggal: 2026-12-25. Kode uji: `scripts/snmp-spike` (baru) dan `crates/snmp-spike` (perbandingan dari
2026-12-24; sudah dihapus dari workspace, masih ada di commit `eb6b9fc`).
Rincian uji lama ada di `Docs/phase-0-report.md`.

## Rekomendasi

| Bagian | Rekomendasi | Syarat |
| --- | --- | --- |
| Klien SNMP | **GO** `async-snmp` `=0.20.0` | Lolos ke minimal satu switch nyata sebelum diandalkan di produksi |
| Penerima trap | **GO sementara** `async-snmp` `NotificationReceiver` | Trap `linkDown`/`linkUp` dari switch nyata terbaca |
| Redaman SFP | **Belum bisa diputuskan** | Merek dan model switch dari Owner |

## Perbandingan library

"Uji" berarti dijalankan di sini, "Kode" berarti dibaca dari sumber library.

| Kriteria | `snmp2` 0.5.3 | `async-snmp` 0.20.0 | `rasn-snmp` 0.30.0 |
| --- | --- | --- | --- |
| Jenis | Klien | Klien, agen, penerima trap | Hanya tipe data dan codec (Kode) |
| v2c GET, GETBULK, WALK | Lolos (Uji); WALK dibuat sendiri | Lolos (Uji) | Tidak ada klien |
| v3 authPriv | Lolos (Uji) | Lolos (Uji) | USM harus dibuat sendiri |
| Timeout dan retry | Harus dibuat sendiri | Bawaan (Uji) | Harus dibuat sendiri |
| Balasan terlambat | Sesi rusak, harus dibuka ulang (Uji) | Aman (Uji) | Tidak berlaku |
| Async Tokio tanpa `spawn_blocking` | Ya (Uji) | Ya (Uji) | Tidak ada I/O |
| Penerima trap dan inform | Hanya mengurai PDU; soket dan balasan inform dibuat sendiri (Kode) | Bawaan: v1, v2c, v3, inform, antrean terbatas (Uji v2c/v3) | Harus dibuat sendiri |
| Kripto | Rust murni (bawaan) atau OpenSSL | Rust murni (bawaan) atau AWS-LC FIPS | Tidak ada |
| Unduhan | 1,6 juta | 57 ribu | 329 ribu |

Kripto Rust murni dipilih karena tidak membutuhkan OpenSSL maupun compiler C saat build.
`rasn-snmp` tidak dipilih: NMS harus menulis sendiri transport, retry, dan seluruh keamanan v3.

## Hasil uji runtime 2026-12-25

| Uji | Hasil |
| --- | --- |
| GET, GETBULK, WALK `ifTable` (44) dan `ifXTable` (36) ke net-snmp | Lolos |
| Perangkat diam: 2 x 300 ms | Lolos, 612 ms |
| Community salah | Ditolak sebagai timeout, seperti seharusnya di v2c |
| Trap v2c `linkDown` dan `linkUp` dengan `ifIndex` | Lolos |
| Inform v2c, termasuk balasannya | Lolos |
| Trap v3 authPriv SHA-256/AES-128 | Lolos |
| Trap community salah dan password v3 salah | Ditolak |
| Tabel redaman MikroTik (**nilai tiruan** dari net-snmp) | Terbaca: -12400 menjadi -12,40 dBm |

Trap tercatat sekitar 15-35 ms setelah perintah kirim dimulai, di komputer yang sama. Ini bukan ukuran jaringan nyata.
Pengirimnya net-snmp, jadi ini uji silang antarimplementasi.

**Belum diuji:** switch nyata, trap v1, packet loss, banjir trap, dan port 162.

## Temuan untuk trap (Phase 3)

1. **Trap adalah UDP dan bisa hilang.** Saat jalur ke POP putus, trap dari sisi seberang bisa ikut tidak sampai.
   Polling dan verifikasi instan tetap wajib, dan sisi yang tidak terjangkau harus menjadi `UNKNOWN`, bukan `DOWN`.
   Akibatnya, syarat "kedua sisi down" bisa tidak pernah terpenuhi pada jalur tunggal. Usulan: `UNKNOWN` di satu sisi
   ditambah `DOWN` di sisi lain juga langsung mengirim WA. **Perlu keputusan Owner.**
2. **IP pengirim bisa berubah oleh NAT Docker.** Di uji ini semua trap tampak dari 127.0.0.1. Pencocokan perangkat dan
   daftar CIDR harus dibuktikan di server Ubuntu, atau collector memakai jaringan host.
3. **`ifIndex` bisa berubah setelah switch reboot.** Cocokkan ulang dengan `ifName` sebelum menyimpulkan jalur putus.
4. **Trap v3 butuh identitas mesin yang permanen** (engine ID dan boots) untuk inform; PoC membuatnya baru tiap jalan.
5. Trap v2c tidak terenkripsi dan mudah dipalsukan. Terima hanya lewat VPN atau jaringan management. Trap hanya memicu
   verifikasi polling, tidak langsung mengubah status.

## Redaman SFP (Phase 4)

`IF-MIB` tidak memuat redaman. OID di bawah dicek ke berkas MIB vendor (salinan LibreNMS).

| Sumber | OID | Isi |
| --- | --- | --- |
| MikroTik `mtxrOpticalTableEntry` | `1.3.6.1.4.1.14988.1.1.19.1.1` | `.2` nama, `.3` RX loss, `.4` TX fault, `.5` panjang gelombang (/100 nm), `.6` suhu, `.7` tegangan (/1000 V), `.8` bias (mA), `.9` TX dan `.10` RX (/1000 dBm), `.11` vendor, `.12` serial |
| Cisco `entSensorValueEntry` | `1.3.6.1.4.1.9.9.91.1.1.1.1` | `.1` tipe (`dBm` = 14), `.2` skala, `.3` presisi, `.4` nilai, `.5` status |
| Generik `entPhySensorEntry` | `1.3.6.1.2.1.99.1.1.1` | Sama, tetapi **tidak punya tipe `dBm`** |
| Inventaris `ENTITY-MIB` | `1.3.6.1.2.1.47.1.1.1.1` | Nama, model, dan serial modul |

- Adapter generik tidak cukup untuk redaman: daya optik hanya bisa dilaporkan sebagai watt atau tipe `other`.
- Tabel MikroTik memakai indeksnya sendiri. Kecocokannya dengan `ifIndex` harus dibuktikan di perangkat nyata; jika
  berbeda, cocokkan lewat nama.
- SFP tanpa DDM tidak melaporkan nilai. Tampilkan "tidak didukung", bukan 0 dBm.

## Checklist Go/No-Go

- [x] v2c GET, GETBULK, WALK, dan timeout
- [x] v3 authPriv, password salah ditolak
- [x] Trap v2c dan v3 dari implementasi lain; kredensial salah ditolak
- [x] Tidak memblokir runtime Tokio, kripto Rust murni
- [ ] Polling ke switch nyata
- [ ] Trap `linkDown`/`linkUp` dari switch nyata
- [ ] Nilai redaman sama dengan yang tampil di switch (selisih paling banyak 0,1 dB)
- [ ] IP pengirim trap tetap asli di server Ubuntu

**NO-GO** bila polling atau trap dari switch nyata gagal dan tidak bisa diatasi lewat konfigurasi.
Cadangannya `snmp2` untuk polling, dengan penerima trap dibuat sendiri di atas pengurai PDU-nya.

## Command uji

Uji ke switch nyata: `scripts/snmp-spike/README.md`. Uji lokal dari root repo, dengan Docker Desktop terbuka:

```powershell
docker compose --profile snmp up -d --wait snmpd
$env:SNMP_COMMUNITY = "public"; $env:SNMP_TARGET = "127.0.0.1:1161"
cargo run --manifest-path scripts/snmp-spike/Cargo.toml -- poll
```
