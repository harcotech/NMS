# Laporan Phase 0 — Evaluasi Library SNMP

Tanggal: 2026-12-24. Kode uji: `crates/snmp-spike`.

## Rekomendasi

**GO bersyarat: SWITCH ke `async-snmp`** (dikunci di `=0.20.0`), dibungkus di balik abstraksi klien SNMP milik NMS.
Syaratnya: mode `--device` berhasil terhadap minimal satu switch nyata, idealnya v2c dan v3, **sebelum Phase 3 dimulai**.

`snmp2` tetap cadangan yang layak. Semua operasi wajib berjalan, tetapi NMS harus menulis sendiri timeout, retry,
WALK, dan pemulihan sesi, dan satu batasannya tidak bisa diatasi dari luar library.

## Hasil uji

Kedua library menjalankan skenario yang sama terhadap agen lokal dengan 200 interface.

| Skenario | `snmp2` 0.5.3 | `async-snmp` 0.20.0 |
| --- | --- | --- |
| v2c GET, GETBULK, WALK (2.606 baris, Counter64) | Lolos | Lolos |
| v3 authPriv: SHA1/AES128, SHA256/AES128, SHA256/AES256, SHA1/AES256 | Lolos | Lolos |
| Password v3 salah ditolak | Lolos | Lolos |
| Sesi v3 pulih setelah perangkat reboot | Lolos | Lolos |
| Timeout 300 ms + 1 retry (sekitar 610 ms) | Lolos, lewat pembungkus | Lolos, bawaan |
| Balasan terlambat | Lolos hanya bila sesi dibuka ulang | Lolos, bawaan |
| 50 perangkat mati ditunggu paralel di satu thread | Lolos, jeda maks 17 ms | Lolos, jeda maks 20 ms |
| 1 perangkat mati tidak menahan 49 lainnya | Lolos | Lolos |
| WALK melewati tipe lawas `UInteger32` | **Gagal** | Lolos |

Verifikasi: `cargo fmt --check` lolos; `cargo clippy --all-targets -- -D warnings` lolos; `cargo test` 26 lolos, 0 gagal;
98 paket di `Cargo.lock` dicek ke OSV, 0 advisory.

## Temuan

1. **`snmp2`: satu balasan telat merusak sesi.** Setiap permintaan berikutnya membaca balasan untuk permintaan
   sebelumnya; 10 dari 10 gagal dalam uji. Solusinya membuka sesi baru setelah timeout, yang untuk v3 berarti
   discovery dan derivasi kunci ulang.
2. **`snmp2`: varbind bertipe tak dikenal menghentikan pembacaan tanpa error.** Data sesudahnya hilang dari respons itu.
3. **`snmp2`: `Security` menurunkan `Debug` beserta password**, sehingga bisa bocor ke log (dari membaca kode).
4. **Kompatibilitas Tokio:** keduanya async asli, jadi `spawn_blocking` tidak diperlukan untuk I/O.
5. **Login v3 memakan CPU di kedua library.** 20 login bersamaan menahan satu thread sekitar 200 ms (sekitar 10 ms per login).
   Di Phase 3, sesi v3 harus dipakai ulang dan login awal disebar. `async-snmp` menyediakan cache `MasterKeys`; belum diuji.
6. **Password privacy yang salah hanya terlihat sebagai timeout** di kedua library. Fitur *Test SNMP* (Phase 2) perlu
   menyebut kemungkinan ini dalam pesannya.

## Risiko `async-snmp`

- Masih muda: rilis pertama Januari 2026, sudah 23 rilis, dan 0.20.0 (22 Desember 2026) memuat breaking change.
  Mitigasi: kunci versi dan batasi pemakaiannya di satu modul.
- Jauh lebih sedikit dipakai: sekitar 57 ribu unduhan, dibanding 1,6 juta untuk `snmp2`.

## Batas pengujian

- Agen uji dibangun dari `async-snmp`. Hasil `snmp2` karena itu merupakan uji silang antarimplementasi, sedangkan hasil
  `async-snmp` menguji dirinya sendiri. Inilah alasan uji switch nyata menjadi syarat.
- Belum ada switch nyata yang diuji. Uji net-snmp menyusul setelah Docker terpasang (lihat Status Gate 0); AES256 dan
  tabel besar hanya diuji terhadap agen lokal.
- Semua uji lewat loopback; packet loss dan latensi jaringan nyata belum tercakup.

## Status Gate 0

- [x] Library: Owner menyetujui `async-snmp` pada 2026-12-24, dengan syarat uji switch nyata berhasil.
- [x] Owner menyetujui penundaan uji switch nyata pada 2026-12-24, karena switch belum tersedia. Phase 1 boleh dimulai
      setelah Docker terpasang.
- [x] Uji silang terhadap net-snmp 5.9.4 di Docker (2026-12-24): v2c, v3 SHA1/AES128, dan v3 SHA256/AES128 lolos di kedua
      library dengan jumlah baris sama (ifTable 44, ifXTable 36). Password auth salah ditolak.
- [ ] **Wajib sebelum Phase 3:** uji `--device` terhadap switch nyata (merek/model belum ditentukan). Jika gagal,
      tinjau ulang pilihan library.
