# snmp-spike (PoC Phase 0, rencana v2.1)

Uji `async-snmp` untuk polling, trap, dan redaman SFP. Bukan kode produksi. Hanya membaca, tidak pernah SET.
Hasil dan rekomendasi: `Docs/PHASE0_SNMP_EVALUATION.md`. Kode perbandingan dengan `snmp2` (dulu `crates/snmp-spike`) ada di riwayat git, commit `eb6b9fc`.

**Status:** sudah dikompilasi dan dijalankan terhadap net-snmp (2026-12-25). Belum diuji ke switch nyata.

Jalankan dari folder ini di PowerShell. Kredensial hanya lewat environment, jangan ditulis ke file.

```powershell
$env:SNMP_TARGET = "192.0.2.10:161"
$env:SNMP_COMMUNITY = Read-Host "Community"
cargo run -- poll      # GET, GETBULK, WALK, dan timeout
cargo run -- optics    # tabel SFP/redaman yang didukung perangkat
```

Menerima trap, lalu cabut dan pasang kabel satu port uji di switch:

```powershell
$env:TRAP_BIND = "0.0.0.0:1162"
cargo run -- trap
```

Untuk trap v3 authPriv (SHA-256/AES-128), isi juga `SNMP_V3_USER`, `SNMP_V3_AUTH_PASS`, dan `SNMP_V3_PRIV_PASS`.
Tujuan trap di switch: IP komputer ini, port 1162. Windows Firewall harus mengizinkan UDP 1162.
Hentikan dengan Ctrl+C.
