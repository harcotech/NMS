# CLAUDE_CODE_PLAN.md

Dokumen rencana eksekusi, standar arsitektur pelengkap, dan *review gate* untuk pengerjaan **NMS (Network Monitoring System)** oleh **Claude Code**.

- **Sumber Awal**: [Plan.Md](file:///c:/laragon/www/NMS/Docs/Plan.Md) (v2.0)
- **Peran**:
  - **User (Owner)**: Penentu prioritas bisnis & keputusan teknis akhir.
  - **Manager & Reviewer (Antigravity)**: Mengatur fase, menjaga scope, mereview hasil kerja Claude Code, memvalidasi kualitas/keamanan/arsitektur di setiap *gate*.
  - **Executor (Claude Code)**: Mengimplementasikan satu fase/slice per instruksi sesuai spesifikasi dan *acceptance criteria*.
- **Status**: Ready for Owner Confirmation (Pre-Phase 0)

---

## 1. Hasil Review atas `Docs/Plan.Md`

Sebelum Claude Code mulai menulis kode, berikut temuan penting dari review `Docs/Plan.Md`:

### Temuan Kritis (Blocker jika dibiarkan)
1. **Dokumen terpotong di baris 232 (Section 4.2)** — `Plan.Md` berhenti tepat setelah tabel OID `System Information`. Belum ada spesifikasi untuk:
   - OID interface (`IF-MIB` / `ifXTable` 64-bit), errors/drops, CPU/Memory multi-vendor, dan LLDP/CDP.
   - Skema database PostgreSQL & strategi retensi time-series.
   - Kontrak REST API & WebSocket.
   - Desain alert engine, state machine availability, dan kalkulasi bandwidth.
   - Keamanan (enkripsi credential SNMP, RBAC, token rotation, validasi target).
   - Strategi testing (simulator SNMP) dan deployment.
2. **Evaluasi library SNMP (`snmp2`) belum tuntas** — Harus dilakukan *spike/PoC* dulu di Phase 0 sebelum mengunci arsitektur worker. Wajib uji: SNMPv2c, SNMPv3 (authPriv), `GET`, `GETBULK`, `WALK`, timeout/retry, dan perilaku async terhadap Tokio (tidak memblokir runtime thread).
3. **Belum ada repository hygiene** — Folder proyek belum memiliki `git`, `.gitignore`, `.env.example`, `CLAUDE.md`, atau CI.
4. **Scope terlalu lebar untuk satu gelombang** — Menyatukan SNMP v3, multi-vendor CPU/Mem, topology LLDP/CDP, Redis, WebSocket, dan historical reporting sejak awal berisiko menghasilkan fitur setengah jadi. Wajib dipisah menjadi **MVP (Phase 0–6)** dan **Post-MVP (Phase 7)**.

### Temuan Arsitektur & Keamanan
5. **Kredensial SNMP at rest** — Community string & SNMPv3 auth/priv passphrase **wajib terenkripsi** (AES-256-GCM) di PostgreSQL menggunakan master key dari environment variable, dan tidak pernah dikembalikan utuh di response API.
6. **Komunikasi Worker → API untuk WebSocket** — Karena API server dan Worker berjalan sebagai proses terpisah, gunakan **PostgreSQL `LISTEN/NOTIFY`** sebagai event bus default di MVP (tanpa wajib menambah Redis). Redis ditunda ke Post-MVP jika dibutuhkan untuk horizontal scaling.
7. **Penamaan file** — `Docs/Plan.Md` memakai kapitalisasi campuran. Di Linux/Docker/git (case-sensitive), standarkan seluruh dokumen/path baru ke lowercase atau konvensi konsisten agar tidak terjadi broken link.

---

## 2. Working Agreement untuk Claude Code

Aturan wajib yang harus diikuti Claude Code di setiap tugas:

1. **Kerjakan hanya 1 fase / 1 task slice aktif.** Jangan melompat ke fase berikutnya tanpa persetujuan Reviewer.
2. **Jangan mengubah scope diam-diam.** Jika menemukan masalah desain atau dependensi tidak cocok, berhenti dan laporkan opsi beserta trade-off-nya.
3. **Tidak boleh meninggalkan placeholder palsu atau silent fallback.** Error harus eksplisit dan terlog dengan `tracing`.
4. **Keamanan default:** tidak ada secret hardcoded, tidak ada kredensial SNMP di log/response API, semua query memakai SQLx parameterized/compile-time checked.
5. **Wajib verifikasi sebelum menyerahkan hasil.** Jalankan command verifikasi fase (build, clippy, test, typecheck) dan lampirkan ringkasan output nyata.
6. **Format laporan akhir setiap fase oleh Claude Code:**
   - Ringkasan perubahan (singkat, poin per poin)
   - Daftar file dibuat/diubah
   - Hasil command verifikasi (pass/fail + catatan warning)
   - Risiko/TODO yang ditemukan untuk diperhatikan Reviewer

---

## 3. Target Struktur Repositori

Gunakan **Cargo Workspace** agar API dan Worker berbagi model, validasi, crypto, dan query database tanpa duplikasi:

```text
NMS/
├── CLAUDE.md                    # Instruksi singkat & konvensi repo untuk Claude Code
├── .env.example                 # Template environment variables (tanpa secret asli)
├── .gitignore
├── Cargo.toml                   # Workspace root (Rust)
├── docker-compose.yml           # Dev/local stack (postgres, snmpsim/target, api, worker, frontend)
├── docker-compose.prod.yml      # Production stack (+ nginx reverse proxy)
├── Docs/
│   ├── Plan.Md                  # Draft awal v2.0 (dipertahankan sebagai referensi)
│   └── CLAUDE_CODE_PLAN.md      # Rencana eksekusi & review gate (file ini)
├── crates/
│   ├── shared/                  # Domain types, config, crypto (AES-256-GCM), error types, DB helpers
│   ├── api/                     # Axum REST API + WebSocket server + auth middleware
│   └── worker/                  # Tokio independent SNMP poller, scheduler, alert evaluator
├── migrations/                  # SQLx PostgreSQL migrations (sequential)
├── frontend/                    # React + TypeScript + Vite + Tailwind + shadcn/ui
├── deploy/
│   ├── nginx/
│   └── docker/
└── scripts/                     # Helper scripts (seed admin, dev check, SNMP smoke test)
```

---

## 4. Spesifikasi Teknis Pelengkap `Docs/Plan.Md`

### 4.1 Matriks OID SNMP

#### System Information (sudah ada di `Plan.Md`)
| Field | OID |
| --- | --- |
| `sysDescr` | `1.3.6.1.2.1.1.1.0` |
| `sysObjectID` | `1.3.6.1.2.1.1.2.0` |
| `sysUpTime` | `1.3.6.1.2.1.1.3.0` |
| `sysContact` | `1.3.6.1.2.1.1.4.0` |
| `sysName` | `1.3.6.1.2.1.1.5.0` |
| `sysLocation` | `1.3.6.1.2.1.1.6.0` |

#### Interface Inventory & Traffic (`IF-MIB` / `ifXTable` — MVP)
Utamakan counter **64-bit (`ifHC*`)** untuk link ≥1 Gbps; fallback ke 32-bit hanya jika perangkat tidak mendukung `ifXTable`.

| Field | OID Prefix | Keterangan |
| --- | --- | --- |
| `ifIndex` | `1.3.6.1.2.1.2.2.1.1` | Index interface |
| `ifDescr` | `1.3.6.1.2.1.2.2.1.2` | Nama/deskripsi legacy |
| `ifType` | `1.3.6.1.2.1.2.2.1.3` | Tipe interface |
| `ifMtu` | `1.3.6.1.2.1.2.2.1.4` | MTU |
| `ifSpeed` | `1.3.6.1.2.1.2.2.1.5` | Kecepatan 32-bit (bps) |
| `ifPhysAddress` | `1.3.6.1.2.1.2.2.1.6` | MAC address |
| `ifAdminStatus` | `1.3.6.1.2.1.2.2.1.7` | 1=up, 2=down, 3=testing |
| `ifOperStatus` | `1.3.6.1.2.1.2.2.1.8` | 1=up, 2=down, dll. |
| `ifInOctets` / `ifOutOctets` | `1.3.6.1.2.1.2.2.1.10` / `.16` | Fallback 32-bit |
| `ifInDiscards` / `ifOutDiscards` | `1.3.6.1.2.1.2.2.1.13` / `.19` | Packet drops |
| `ifInErrors` / `ifOutErrors` | `1.3.6.1.2.1.2.2.1.14` / `.20` | Interface errors |
| `ifName` | `1.3.6.1.2.1.31.1.1.1.1` | Nama standar (`Gi0/1`, `ether1`) |
| `ifHCInOctets` | `1.3.6.1.2.1.31.1.1.1.6` | Counter RX 64-bit |
| `ifHCOutOctets` | `1.3.6.1.2.1.31.1.1.1.10` | Counter TX 64-bit |
| `ifHighSpeed` | `1.3.6.1.2.1.31.1.1.1.15` | Kecepatan (Mbps) |
| `ifAlias` | `1.3.6.1.2.1.31.1.1.1.18` | Deskripsi admin/port label |

#### CPU, Memory & Topology (Post-MVP — Phase 7)
- Gunakan pola **adapter/driver per vendor** berbasis `sysObjectID` (mis. Generic `HOST-RESOURCES-MIB`, Cisco, MikroTik, Juniper, Ubiquiti) agar core poller tidak penuh `if/else` vendor.
- Topology discovery memakai `LLDP-MIB` (`1.0.8802.1.1.2.1.4`) dan opsional `CISCO-CDP-MIB` (`1.3.6.1.4.1.9.9.23.1.2.1`).

### 4.2 Entitas Inti Database (PostgreSQL + SQLx)

Tabel inti untuk MVP:
1. `users`: `id (uuid)`, `username`, `email`, `password_hash (argon2id)`, `role (admin|operator|viewer)`, `is_active`, `created_at`, `updated_at`.
2. `refresh_tokens`: `id`, `user_id`, `token_hash`, `expires_at`, `revoked_at`, `created_at`.
3. `devices`: `id (uuid)`, `name`, `hostname_or_ip`, `vendor`, `model`, `snmp_version (v2c|v3)`, `snmp_port (default 161)`, `poll_interval_sec`, `enabled`, `status (unknown|up|down)`, `consecutive_failures`, `sys_descr`, `sys_object_id`, `sys_uptime_cs`, `sys_name`, `sys_location`, `sys_contact`, `last_polled_at`, `last_seen_at`, `created_at`, `updated_at`.
4. `device_snmp_credentials`: `device_id (pk/fk)`, `community_enc`, `v3_username`, `v3_security_level`, `v3_auth_protocol`, `v3_auth_key_enc`, `v3_priv_protocol`, `v3_priv_key_enc`, `nonce_meta`, `updated_at`.
5. `interfaces`: `id (uuid)`, `device_id`, `if_index`, `if_name`, `if_descr`, `if_alias`, `mac_address`, `speed_bps`, `admin_status`, `oper_status`, `is_monitored`, `last_seen_at`, unique `(device_id, if_index)`.
6. `interface_metrics`: `id (bigserial)`, `interface_id`, `collected_at`, `rx_octets`, `tx_octets`, `rx_bps`, `tx_bps`, `rx_errors`, `tx_errors`, `rx_discards`, `tx_discards`, `oper_status`. Index wajib: `(interface_id, collected_at DESC)`.
7. `device_metrics`: `id (bigserial)`, `device_id`, `collected_at`, `is_reachable`, `rtt_ms`, `sys_uptime_cs`, `cpu_percent (nullable)`, `memory_percent (nullable)`. Index wajib: `(device_id, collected_at DESC)`.
8. `alerts`: `id (uuid)`, `device_id`, `interface_id (nullable)`, `rule_type`, `severity (info|warning|critical)`, `status (open|acknowledged|resolved)`, `message`, `dedup_key`, `triggered_at`, `acknowledged_by`, `acknowledged_at`, `resolved_at`.
9. `alert_rules` / `settings`: konfigurasi threshold global/per-device (flapping threshold, retention days, high utilization %, error spike).

*Catatan performa*: siapkan sejak awal agar `interface_metrics` dan `device_metrics` mudah dipartisi bulanan atau diberi retention pruning job (default 30 hari raw metrics di MVP).

### 4.3 Aturan Kalkulasi & Reliabilitas Worker
- **Concurrency control**: gunakan `tokio::sync::Semaphore` untuk membatasi jumlah polling SNMP paralel (default mis. 50) agar worker & jaringan tidak jenuh.
- **Timeout & retry**: default timeout 3 detik, max retry 1–2 dengan jitter; gagal satu perangkat tidak boleh mengganggu perangkat lain.
- **Bandwidth delta (`rx_bps` / `tx_bps`)**:
  - `delta_bytes * 8 / delta_seconds` (wajib memakai `delta_seconds > 0`).
  - Jika `sysUpTime` turun (device reboot) atau `current_counter < previous_counter` (counter reset/wrap tanpa 64-bit), simpan `rx_bps/tx_bps = NULL` pada sampel transisi tersebut (jangan hasilkan angka negatif atau lonjakan palsu).
- **Anti-flapping availability**: perangkat baru berubah ke `down` setelah `N` kegagalan berturut-turut (default `3`), dan kembali `up` setelah `1` atau `2` sukses berturut-turut (configurable).
- **Alert deduplikasi**: hanya 1 alert `open` per `dedup_key` (mis. `device:{id}:down`, `iface:{id}:link_down`). Saat kondisi normal, auto-resolve.
- **Real-time event**: Worker mengirim `NOTIFY nms_events, '<json>'` di PostgreSQL saat status berubah, sampel traffic baru tersedia, atau alert berubah. API server menjalankan listener task dan mem-broadcast ke WebSocket client terautentikasi.

### 4.4 Baseline Keamanan
- Password user: `Argon2id`.
- Auth API: Access JWT berumur pendek (mis. 15 menit) + Refresh token acak yang di-hash di DB dengan rotation & revoke.
- RBAC:
  - `admin`: penuh (user, device, credentials, settings, ack/resolve alert).
  - `operator`: kelola device monitoring & ack/resolve alert (tidak kelola user).
  - `viewer`: read-only dashboard, device, metrics, alert.
- Enkripsi kredensial SNMP: `AES-256-GCM` dengan key 32-byte dari env `SNMP_CRYPTO_KEY`. Secret tidak pernah masuk log/tracing span.
- WebSocket `/ws`: autentikasi saat handshake (validasi token sebelum upgrade atau ticket one-time agar JWT tidak mudah bocor di log URL).
- Rate limit & request validation (`validator`), CORS eksplisit dari env.

---

## 5. Rencana Fase Eksekusi (Claude Code)

### Phase 0 — Repository Bootstrap & SNMP Library Spike (Go/No-Go)
**Tujuan**: Menyiapkan fondasi repo dan membuktikan pilihan library SNMP sebelum seluruh arsitektur dibangun.

- **In Scope**:
  - `git init`, `.gitignore`, `.env.example`, `CLAUDE.md` (ringkas: arsitektur, command standar, rules keamanan).
  - Evaluasi crate `snmp2` (dan 1 alternatif jika `snmp2` kurang memenuhi syarat) menggunakan mini benchmark/PoC binary di `scripts/` atau `crates/snmp-spike`.
  - Uji terhadap target SNMP simulator lokal (container `snmpsim` atau SNMP agent Docker) untuk:
    - SNMPv2c `GET`, `GETBULK`, `WALK`
    - SNMPv3 (minimal `authPriv` SHA/AES jika didukung)
    - Timeout saat target unreachable
    - Pembuktian tidak memblokir Tokio runtime (atau dokumentasi wrapper `spawn_blocking` jika API sinkron)
- **Out of Scope**: Schema DB penuh, Axum API, React UI.
- **Verifikasi**:
  - `cargo check` / `cargo test` pada spike
  - Log hasil uji v2c, v3, timeout, `GETBULK`, `WALK`
  - Catatan rekomendasi keputusan library (`ADOPT snmp2` / `ADOPT + spawn_blocking` / `SWITCH to <crate>`)
- **Review Gate 0 (Manager & Reviewer)**:
  - Apakah v2c + v3 + timeout + walk benar-benar terverifikasi di runtime?
  - Apakah ada risiko blocking I/O atau dependensi tidak terawat?
  - Go/No-Go untuk lanjut ke Phase 1.

---

### Phase 1 — Cargo Workspace, Config & Database Foundation
**Tujuan**: Workspace Rust bersih, konfigurasi tervalidasi, migrasi PostgreSQL awal, dan dev infra Docker Compose.

- **In Scope**:
  - Cargo workspace: `crates/shared`, `crates/api`, `crates/worker`.
  - `crates/shared`: typed config loader (env), `AppError`, helper crypto `AES-256-GCM` (unit test round-trip + invalid key/nonce), tracing setup (JSON/pretty).
  - `migrations/`: skema inti dari Section 4.2 (users, refresh_tokens, devices, device_snmp_credentials, interfaces, interface_metrics, device_metrics, alerts, alert_rules).
  - `docker-compose.yml` lokal: PostgreSQL (+ optional `snmpsim` service untuk test otomatis).
  - Endpoint minimal `GET /api/v1/health` (cek liveness & koneksi DB) di `crates/api`.
- **Out of Scope**: Auth penuh, polling worker, frontend.
- **Verifikasi**:
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - Migrasi SQLx sukses dijalankan up dari DB kosong (`docker compose up -d postgres` + migrate).
- **Review Gate 1**:
  - Constraint & index database benar (`(interface_id, collected_at DESC)`, unique `(device_id, if_index)`, FK cascade/restrict tepat).
  - Helper enkripsi aman (random nonce unik tiap enkripsi, tidak panic di input rusak).
  - Tidak ada secret default berbahaya di production path.

---

### Phase 2 — Auth, RBAC & Device Inventory API
**Tujuan**: API backend aman untuk autentikasi user dan manajemen perangkat switch beserta kredensial SNMP terenkripsi.

- **In Scope**:
  - Auth endpoints: `POST /api/v1/auth/login`, `POST /api/v1/auth/refresh`, `POST /api/v1/auth/logout`, `GET /api/v1/auth/me`.
  - Seed script / CLI command untuk membuat initial admin user (tanpa hardcode password di kode).
  - RBAC middleware (`admin`, `operator`, `viewer`).
  - Device CRUD: `GET/POST /api/v1/devices`, `GET/PATCH/DELETE /api/v1/devices/:id`, `POST /api/v1/devices/:id/test-snmp` (uji koneksi langsung memakai library hasil Phase 0).
  - Enkripsi kredensial SNMP saat create/update; response API hanya mengembalikan indikator masked (mis. `has_community: true`, tidak pernah plaintext).
  - User management endpoints khusus `admin`.
- **Out of Scope**: Polling terjadwal, historical charts, WebSocket, frontend.
- **Verifikasi**:
  - Unit & integration tests untuk auth flow, RBAC (401/403), validation error (400/422), device CRUD, dan pembuktian kredensial tersimpan terenkripsi di DB & tidak bocor di response API.
  - `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace`.
- **Review Gate 2**:
  - Tidak ada mass assignment atau bypass RBAC.
  - Input hostname/IP, port, poll_interval tervalidasi ketat.
  - Error JSON konsisten dan tidak membocorkan stack trace / SQL detail.

---

### Phase 3 — Independent SNMP Monitoring Worker
**Tujuan**: Proses worker independen yang melakukan discovery interface, polling terjadwal, kalkulasi bandwidth, evaluasi alert, dan emit event real-time.

- **In Scope**:
  - Scheduler dengan bounded concurrency (`Semaphore`), graceful shutdown (`SIGTERM`/`SIGINT`), dan reload daftar device aktif periodik dari DB.
  - SNMP client abstraction di `crates/worker` (mudah di-mock untuk unit test).
  - Polling `System Information`, `IF-MIB` / `ifXTable` (64-bit `ifHC*` dengan fallback 32-bit).
  - Penyimpanan `device_metrics`, upsert `interfaces`, insert `interface_metrics`.
  - Kalkulasi `rx_bps`/`tx_bps` dengan guard counter reset & device reboot (`sysUpTime` drop).
  - Availability state machine anti-flapping + Alert evaluator dengan deduplikasi & auto-resolve.
  - PostgreSQL `NOTIFY nms_events` untuk perubahan status, alert, dan traffic update.
- **Out of Scope**: CPU/Mem multi-vendor khusus, LLDP/CDP, notifikasi eksternal (Telegram/Email).
- **Verifikasi**:
  - Unit tests kalkulasi delta bps (normal, 64-bit, 32-bit fallback, counter reset, device reboot, `delta_t = 0`), anti-flapping state machine, dan alert dedup/resolve.
  - Integration test worker terhadap simulator SNMP lokal: data masuk DB, disconnect memicu alert setelah N kali gagal, reconnect me-resolve alert.
- **Review Gate 3**:
  - Tidak ada unbounded task spawning atau memory leak potensial.
  - Satu switch timeout/rusak tidak menahan antrian polling switch lain.
  - Dekripsi kredensial hanya di memori saat polling, tidak pernah di-log.

---

### Phase 4 — Monitoring, Dashboard, Alert & WebSocket API
**Tujuan**: Menyediakan seluruh REST API dan live WebSocket stream yang dibutuhkan dashboard frontend.

- **In Scope**:
  - Dashboard summary: `GET /api/v1/dashboard/summary` (total/up/down devices, active alerts by severity, top utilization interfaces).
  - Device monitoring: `GET /api/v1/devices/:id/metrics` (range & bucket aggregation `1m`/`5m`/`1h`/`1d`), `GET /api/v1/devices/:id/interfaces`.
  - Interface monitoring: `GET /api/v1/interfaces/:id/metrics` (RX/TX bps, errors, discards, status history).
  - Alert API: `GET /api/v1/alerts` (filter status/severity/device, pagination), `POST /api/v1/alerts/:id/acknowledge`, `POST /api/v1/alerts/:id/resolve`.
  - WebSocket endpoint `/api/v1/ws`: terhubung ke Postgres `LISTEN nms_events`, broadcast event ke klien terautentikasi (gunakan short-lived WS ticket dari `POST /api/v1/auth/ws-ticket` atau header/subprotocol aman).
  - Retention background job atau command (default hapus raw metrics > 30 hari).
- **Out of Scope**: Export PDF/CSV lanjutan, topology graph API.
- **Verifikasi**:
  - Integration test endpoint summary, filter/pagination, time-range query, invalid range, ack/resolve RBAC, dan test koneksi WS + auth rejection.
  - Pastikan semua query list memiliki pagination & limit maksimum.
- **Review Gate 4**:
  - Query agregasi tidak melakukan full scan berbahaya tanpa index/bound waktu.
  - WS listener auto-reconnect jika koneksi Postgres `LISTEN` terputus.
  - Format payload API & WS terdokumentasi ringkas (kontrak untuk Phase 5).

---

### Phase 5 — Frontend React + TypeScript Dashboard
**Tujuan**: Membangun UI operasional yang responsif, informatif, dan tersambung penuh ke REST API & WebSocket backend.

- **In Scope**:
  - Setup `frontend/`: Vite + React + TypeScript + Tailwind CSS + shadcn/ui + React Router + TanStack Query + Axios + Zustand + Recharts + Lucide React + date-fns.
  - Auth flow (login, protected routes, silent token refresh, logout, role-aware UI).
  - Halaman MVP:
    1. **Dashboard**: KPI status switch, jumlah alert aktif, ringkasan traffic/top interfaces, status live WS.
    2. **Devices**: list + filter/search + status badge, form add/edit (SNMP v2c/v3 dynamic fields), tombol *Test SNMP*, detail view.
    3. **Device Detail & Interfaces**: info system, uptime, daftar interface (admin/oper status, speed, errors/drops), toggle monitor.
    4. **Traffic Charts**: grafik RX/TX bandwidth (Recharts) dengan selector range (`1h`, `6h`, `24h`, `7d`) & pembaruan near real-time via WS.
    5. **Alerts**: daftar alert, filter severity/status, aksi Acknowledge & Resolve.
    6. **Users (admin only)**: manajemen user & role dasar.
  - State lengkap di setiap halaman: loading skeleton, empty state, error state, reconnect indicator WS.
- **Out of Scope**: Network topology canvas (Phase 7), dark/light theme berlebihan jika menunda MVP (pilih satu default bersih dulu atau token Tailwind siap-theme).
- **Verifikasi**:
  - `npm run build` / `pnpm build` (tanpa error TS)
  - `tsc --noEmit`
  - `npm run lint`
  - Smoke test manual/browser: login → tambah device simulator → lihat live update & chart → ack alert.
- **Review Gate 5**:
  - Tidak ada `any` liar di API client types; tipe konsisten dengan kontrak Phase 4.
  - Token tidak dibiarkan rentan (refresh handling bersih tanpa infinite loop).
  - Error API ditampilkan jelas ke user.

---

### Phase 6 — Hardening, E2E Verification & Production Deployment
**Tujuan**: Memastikan aplikasi siap deploy di Ubuntu Linux dengan Docker Compose + Nginx.

- **In Scope**:
  - Multi-stage `Dockerfile` untuk `api`, `worker`, dan `frontend` (non-root user, image ramping).
  - `docker-compose.prod.yml` + konfigurasi `Nginx` (reverse proxy REST, WebSocket upgrade headers, security headers, gzip, max body size).
  - Rate limiting pada endpoint auth & test-snmp.
  - Graceful shutdown check, healthcheck Docker, backup/restore note untuk PostgreSQL.
  - End-to-end smoke test suite di lingkungan compose penuh (API + Worker + Postgres + Simulator + Frontend).
  - Runbook operasional singkat (`Docs/DEPLOYMENT.md`).
- **Verifikasi**:
  - `docker compose -f docker-compose.prod.yml config`
  - Build seluruh image sukses
  - Smoke test healthcheck, login, polling simulator, WS upgrade lewat Nginx.
- **Review Gate 6 (Release Readiness)**:
  - Checklist keamanan terpenuhi (TLS readiness, secret via env/secrets, non-root containers, CORS terbatas, DB tidak expose ke publik).
  - Tidak ada critical/high issue tersisa dari review.

---

### Phase 7 — Post-MVP Roadmap (Setelah Phase 6 Stabil)
Urutkan sesuai kebutuhan operasional aktual:
1. **Multi-vendor CPU & Memory adapters** (Cisco, MikroTik, Juniper, Ubiquiti, generic HOST-RESOURCES-MIB).
2. **LLDP / CDP Discovery & Network Topology Visualization** (auto-neighbor mapping + React Flow / graph view).
3. **External Alert Notifications** (Webhook, Telegram, Email/SMTP) dengan throttling & template.
4. **Historical Reporting** (CSV/PDF export, SLA availability report bulanan).
5. **Redis Scale-Out** (opsional jika perlu multi-replica API/Worker).

---

## 6. Definition of Done & Checklist Reviewer

Setiap fase **belum dianggap selesai** sebelum memenuhi seluruh checklist berikut:

- [ ] Scope sesuai fase aktif (tidak ada perubahan liar ke fase lain).
- [ ] Kode terformat & lolos lint/clippy/typecheck tanpa error.
- [ ] Test relevan ditambahkan & benar-benar dijalankan (output nyata dilaporkan).
- [ ] Kredensial SNMP, JWT, dan password tidak pernah bocor di log, API response, atau commit.
- [ ] Error handling eksplisit (tanpa unwrap/expect liar di production path Rust).
- [ ] Query DB aman (parameterized) & ber-index untuk query daftar/time-series.
- [ ] Dokumentasi perubahan/kontrak API diperbarui jika berubah.

---

## 7. Keputusan Terbuka untuk Owner (Sebelum Phase 0 Dimulai)

Mohon konfirmasi agar Phase 0 bisa langsung diberikan ke Claude Code:

1. **Prioritas versi SNMP saat MVP**: Langsung wajib `v2c + v3` di Phase 0–3, atau `v2c` dulu untuk percepatan PoC lalu `v3` tetap diuji di Phase 0? *(Rekomendasi: uji keduanya di Phase 0 spike, lalu implementasikan keduanya di worker jika crate mendukung bersih).*
2. **Target vendor switch nyata**: Merek/model switch apa yang akan dimonitor pertama kali (Cisco, MikroTik, Ruijie, Aruba, Juniper, TP-Link, dll.)? Ini menentukan prioritas profile simulator & adapter Phase 7.
3. **Package manager frontend**: `npm` atau `pnpm`? *(Rekomendasi: `pnpm` atau `npm` konsisten di `CLAUDE.md` dan Dockerfile).*
4. **Retensi raw metrics default**: 30 hari cukup untuk MVP, atau butuh 90+ hari / TimescaleDB? *(Rekomendasi: PostgreSQL biasa + retention 30 hari untuk MVP).*
5. **Deployment target**: Single Linux Ubuntu VM dengan Docker Compose + Nginx + HTTPS (Certbot/reverse proxy existing)?

---

## 8. Prompt Awal Siap Pakai untuk Claude Code (Phase 0)

Setelah Owner menyetujui poin di Bagian 7, berikan prompt berikut ke Claude Code:

```text
Baca Docs/Plan.Md dan Docs/CLAUDE_CODE_PLAN.md terlebih dahulu.
Tugasmu saat ini HANYA mengerjakan Phase 0 (Repository Bootstrap & SNMP Library Spike).
Jangan lanjut ke Phase 1 sebelum di-review dan disetujui.

Deliverables Phase 0:
1. Inisialisasi git repository, buat .gitignore (Rust, Node, .env, IDE), .env.example (tanpa secret asli), dan CLAUDE.md berisi aturan kerja dari Bagian 2 serta konvensi repo.
2. Evaluasi crate `snmp2` (dan catat 1 alternatif bila ada blocker) melalui spike/PoC kecil terhadap target SNMP lokal (Docker snmpsim atau mock agent).
3. Verifikasi secara nyata: SNMPv2c GET/GETBULK/WALK, dukungan SNMPv3 (minimal authPriv jika didukung), timeout saat target tidak merespons, dan kompatibilitas async terhadap Tokio (catat apakah butuh spawn_blocking).
4. Berikan rekomendasi final GO/NO-GO untuk library SNMP beserta laporan akhir sesuai format Bagian 2 CLAUDE_CODE_PLAN.md.
```
