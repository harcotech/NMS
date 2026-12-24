# snmp-spike

Bukti uji Phase 0 untuk memilih library SNMP. Bukan kode produksi. Hasil dan rekomendasi: `Docs/phase-0-report.md`.

```sh
cargo run -p snmp-spike     # tabel PASS/FAIL; "tipe lawas" pada Snmp2 memang FAIL (batasan yang diketahui)
cargo test -p snmp-spike
```

## Uji ke switch nyata

Hanya membaca (GET/WALK). Kredensial diambil dari environment, jangan ditulis ke file. Contoh PowerShell:

```powershell
$env:SNMP_TARGET = "192.0.2.10:161"
$env:SNMP_COMMUNITY = Read-Host "Community"
cargo run -p snmp-spike -- --device
```

Untuk v3 authPriv, isi `SNMP_V3_USER`, `SNMP_V3_AUTH_PASS`, `SNMP_V3_PRIV_PASS`, dan `SNMP_V3_PROFILE`
(`sha1-aes128`, `sha256-aes128`, `sha256-aes256`, atau `sha1-aes256`).
