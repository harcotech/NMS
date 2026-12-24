# Laporan Phase 2: Auth, RBAC, dan Device Inventory API

Tanggal: 2026-12-24. Status: disetujui untuk lanjut.

## Ringkasan

- Login, refresh, logout, dan `me`. Access token JWT HS256 15 menit; refresh token acak 256-bit yang disimpan sebagai
  hash, dirotasi setiap dipakai, dan dikirim lewat cookie `HttpOnly; Secure; SameSite=Strict`.
- Password di-hash Argon2id. Admin pertama dibuat lewat `nms-api create-admin`; tidak ada password bawaan.
- Role dan status user dibaca dari database di setiap permintaan, jadi penonaktifan langsung berlaku.
- CRUD perangkat, manajemen user, dan `POST /devices/{id}/test-snmp`.
- Kredensial SNMP dienkripsi AES-256-GCM. Respons hanya memuat penanda seperti `has_community`.
- `crates/shared/src/snmp.rs` menjadi satu-satunya pintu ke `async-snmp` dan akan dipakai worker di Phase 3.

## Endpoint dan hak akses

Semua di bawah `/api/v1`.

| Endpoint | viewer | operator | admin |
| --- | --- | --- | --- |
| `POST /auth/login`, `/auth/refresh`, `/auth/logout` | publik | publik | publik |
| `GET /auth/me` | ya | ya | ya |
| `GET /devices`, `GET /devices/{id}` | ya | ya | ya |
| `PATCH /devices/{id}`: nama, vendor, model, interval, aktif | - | ya | ya |
| `PATCH /devices/{id}`: alamat, port, kredensial | - | - | ya |
| `POST /devices/{id}/test-snmp` | - | ya | ya |
| `POST /devices`, `DELETE /devices/{id}` | - | - | ya |
| `GET/POST /users`, `PATCH/DELETE /users/{id}` | - | - | ya |

## Keputusan yang perlu disetujui

1. **Operator tidak boleh mengubah alamat, port, atau kredensial.** Bila boleh, operator dapat mengarahkan community
   tersimpan ke host miliknya sendiri lalu membacanya.
2. **Refresh token yang dipakai ulang menutup semua sesi user itu,** karena bisa berarti token dicuri. Akibatnya
   frontend (Phase 5) harus memastikan hanya satu refresh berjalan pada satu waktu, termasuk antartab.
3. **Refresh token berlaku 7 hari** sejak rotasi terakhir (`JWT_REFRESH_TTL_SECONDS`).
4. **Password 12 sampai 128 karakter,** tanpa aturan campuran simbol.
5. **Admin aktif terakhir tidak bisa dihapus, dinonaktifkan, atau diturunkan.**

## Berkas

- Baru: `crates/api/src/{auth,credentials,devices,error,extract,password,users}.rs`, `crates/shared/src/snmp.rs`,
  `crates/api/tests/{auth,devices,users}.rs`, `crates/api/tests/common/mod.rs`, `crates/shared/tests/snmp.rs`.
- Diubah: `crates/api/src/{lib,main}.rs`, `crates/api/tests/health.rs`, `crates/shared/src/{config,lib}.rs`,
  `Cargo.toml` (root, api, shared, snmp-spike), `Cargo.lock`, `.env.example`, `CLAUDE.md`.
- Tidak ada migrasi baru.
- Dependensi utama baru: `argon2`, `jsonwebtoken` (backend `rust_crypto`), `axum-extra`, `validator`, `time`,
  `rpassword`.

## Hasil verifikasi

| Pemeriksaan | Hasil |
| --- | --- |
| `cargo fmt --check` | Lolos |
| `cargo clippy --workspace --all-targets -- -D warnings` | Lolos, 0 warning |
| `cargo test --workspace` | 64 lolos, 0 gagal (23 baru) |
| Advisory OSV | 299 paket, 0 advisory |
| Nilai rahasia `.env` di berkas repo | Tidak ditemukan |
| Password, token, dan community di log level debug | Tidak ditemukan |

Yang dibuktikan test: 401 di semua route privat tanpa token; matriks role; token palsu, kedaluwarsa, dan `alg: none`
ditolak; rotasi dan pemakaian ulang refresh token, termasuk serentak; field asing ditolak (mass assignment); rahasia
tidak ada di isi tabel maupun respons; community tersimpan benar-benar terkirim saat uji SNMP.

Uji langsung lewat API yang berjalan terhadap net-snmp 5.9.4 di Docker:

```text
v2c benar          true 7ms    SW-NETSNMP
v2c salah          false 6018ms timeout
v3 sha1/aes128     true 15ms   SW-NETSNMP
v3 sha256/aes128   true 16ms   SW-NETSNMP
v3 user salah      false 6011ms unknown_user
v3 auth salah      false 6017ms wrong_auth
v3 priv salah      false 6031ms timeout
```

Uji ini menemukan satu bug yang sudah diperbaiki: penyebab kegagalan v3 tidak dikenali sehingga pesan mentah library
yang tampil. Test regresinya ada di `crates/shared/tests/snmp.rs`.

## Risiko dan TODO

- **Belum ada pembatasan percobaan login.** Sesuai rencana, rate limiting masuk Phase 6. Jangan buka API ke internet
  sebelum itu.
- Community v2c atau password privacy v3 yang salah tidak bisa dibedakan dari perangkat mati, karena perangkat diam.
- Uji SNMP yang gagal memakan waktu sekitar 6 detik (3 detik, satu kali ulang).
- Log menulis username pada login gagal. User yang salah mengetik password di kolom username akan membuatnya tercatat.
- `COOKIE_SECURE=false` di `.env` lokal hanya untuk pengembangan; nilai bawaannya `true`.
- **Uji switch nyata belum dilakukan** karena switch belum ada. Lihat status gate di bawah.

## Status Gate 2

- [x] Saat diminta menyetujui Phase 2 beserta lima keputusan di atas, owner menjawab "langsung semua phase" (2026-12-24).
  Ini dibaca sebagai persetujuan untuk lanjut tanpa berhenti di tiap gate.
- [ ] Uji switch nyata: belum dilakukan. Phase 3 dikerjakan terhadap net-snmp, dan uji ini menjadi syarat sebelum
  dipakai di produksi.
