# CLAUDE_CODE_PLAN.md

Dokumen rencana eksekusi, standar arsitektur pelengkap, dan *review gate* untuk pengerjaan **NMS (Network Monitoring System)** oleh **Claude Code**.

- **Sumber Awal**: [Plan.Md](file:///c:/laragon/www/NMS/Docs/Plan.Md) (v2.0) + tambahan kebutuhan NOC/ISP (Realtime, WA Group Link-Pair, SFP/DOM Redaman, Centralized Syslog)
- **Versi Dokumen**: 2.1 (Revised after Owner Requirement Expansion & Stability Review)
- **Peran**:
  - **User (Owner)**: Penentu prioritas bisnis & keputusan teknis akhir.
  - **Manager & Reviewer (Antigravity)**: Mengatur fase, menjaga scope, mereview hasil kerja Claude Code, memvalidasi kualitas/keamanan/arsitektur di setiap *gate*.
  - **Executor (Claude Code)**: Mengimplementasikan satu fase/slice per instruksi sesuai spesifikasi dan *acceptance criteria*.
- **Status**: Ready for Owner Confirmation (Pre-Phase 0)

---

## 1. Hasil Review Atas Kebutuhan Awal & Tambahan

### 1.1 Temuan Kritis dari `Docs/Plan.Md`
1. **Dokumen terpotong di baris 232 (Section 4.2)** — berhenti tepat setelah tabel OID `System Information`. Belum ada spesifikasi `IF-MIB`/`ifXTable`, DOM/SFP, Syslog, Trap, skema DB, kontrak API/WS, alert engine, keamanan, testing, dan deployment.
2. **Evaluasi library SNMP (`snmp2` vs `async-snmp`) belum terverifikasi runtime** — wajib dilakukan *spike/PoC* di Phase 0.
3. **Belum ada repository hygiene** — belum ada `git`, `.gitignore`, `.env.example`, `CLAUDE.md`, atau CI.
4. **Environment lokal saat ini**: `git`, `node`, `npm`, dan `claude` (`2.0.55`) tersedia; `rustc`, `cargo`, `docker`, `psql`, dan `pnpm` **belum terpasang** di Windows PATH.

### 1.2 Review & Perbaikan Arsitektur untuk Kebutuhan Baru (NOC/ISP)
Kebutuhan baru Anda **tidak stabil** jika hanya ditempelkan di atas polling SNMP biasa. Berikut perbaikan arsitektur agar cepat, akurat, dan tahan banting:

1. **Zero-Delay Gangguan → Wajib Hybrid Event-Driven (bukan polling saja)**
   - Polling SNMP tiap 30–60 detik **pasti telat**.
   - Solusi stabil: gabungkan **SNMP Trap Receiver (`linkDown`/`linkUp`)** + **Syslog Receiver (event interface real-time)** + **Targeted Instant SNMP Verification Poll** (cek ulang `ifOperStatus` kedua sisi jalur segera setelah event masuk) + **Scheduled Polling** sebagai jaring pengaman jika paket UDP drop atau switch mati total.
2. **Korelasi Jalur Antar POP (`POP Pamah -> POP Mahadir`) → Link-Pair State Machine**
   - Tambahkan entitas eksplisit `network_links` (pasangan Sisi A ↔ Sisi B).
   - **Tambahan penting (edge case!)**:
     - `UP`: A `up` AND B `up` → kirim WA `UP` (+ durasi downtime).
     - `DOWN`: A `down` AND B `down` → **kirim WA `DOWN` instan (`HH:mm:ss WIB`)**.
     - `DEGRADED / HALF_DOWN`: hanya 1 sisi `down` (indikasi putus 1 core RX/TX, *unidirectional fiber*, atau sisi lawan hang) → **jangan disembunyikan!** Konfigurasikan per-link apakah WA dikirim sebagai peringatan `DEGRADED` atau dicatat di dashboard saja.
     - `UNKNOWN / DEVICE_DOWN`: jika salah satu switch tidak reachable, tandai status sisi tersebut `device_down` (bukan tetap `up` lama).
   - **Anti-Spam Tanpa Menunda Gangguan Pertama**:
     - Transisi pertama `UP -> DOWN` → **0 detik artificial delay** (kirim segera setelah verifikasi instan selesai).
     - Transisi `DOWN -> UP` → instan (opsional *settle delay* 3–5 detik khusus link yang sering goyang).
     - **Flap Suppression**: jika jalur naik-turun `> 5x` dalam 5 menit, kirim 1 pesan `FLAPPING DETECTED` dan tahan pengulangan sampai stabil (semua perubahan tetap tercatat detik-per-detik di dashboard).
3. **Notifikasi Group WhatsApp → Transactional Outbox + Provider Pluggable + Fallback**
   - Jangan kirim HTTP request WA langsung di jalur trap/syslog (bisa memblokir atau hilang jika gateway lag).
   - Gunakan tabel **`notification_outbox`** (atomic write bersama event alert) + worker dispatcher dengan **retry + exponential backoff + rate limit per grup**.
   - Abstraksi `WhatsappProvider` agar bisa pakai self-hosted (`WAHA` / `Evolution API` / `Baileys`) atau gateway hosted (`Fonnte` / `Wablas`).
   - **Rekomendasi keamanan & stabilitas**: pakai **nomor WA khusus bot** (risiko ban/logout QR!), whitelist hanya group internal, tampilkan **status koneksi WA Gateway** di dashboard, dan **siapkan opsi fallback Telegram Bot** jika sesi WA terputus.
4. **Redaman Optik / SFP (DOM/DDM) → Wajib Vendor Adapter**
   - `IF-MIB` **tidak** memuat nilai redaman (`dBm`), suhu, tegangan, atau serial SFP!
   - Gunakan `OpticsAdapter` per vendor berbasis `sysObjectID` (`ENTITY-SENSOR-MIB`, MikroTik `MIKROTIK-MIB`, Cisco `CISCO-ENTITY-SENSOR-MIB`, Huawei/ZTE/Ruijie/Juniper sesuai perangkat Anda).
   - Simpan **tren historis redaman** (`interface_optics_metrics`) agar teknisi bisa mendeteksi *fiber bending*/konektor kotor **sebelum** jalur putus total.
   - Threshold warning/critical (`dBm`) **wajib configurable per interface/link** karena tiap tipe SFP (SR/LR/ER/ZX/BiDi) punya optical budget berbeda.
5. **Centralized Syslog Semua Perangkat → Collector Terisolasi + Proteksi Log Storm**
   - Pisahkan **Syslog Collector** (UDP/TCP RFC 3164 & RFC 5424) dengan bounded channel (`mpsc`) + **batch insert** (mis. tiap 200ms / 100 log) agar tidak mengunci PostgreSQL.
   - **Wajib** partisi/retensi log (default 14–30 hari) dan **rate limit per device** (bila 1 switch error dan mengirim ribuan log/detik, drop level `debug` + beri 1 alert `LOG_STORM_DETECTED` supaya disk/DB tidak tumbang).
6. **Sinkronisasi Waktu & Maintenance Mode (Tambahan Stabilitas)**
   - **NTP wajib aktif** pada server NMS dan seluruh switch supaya timestamp `jam:menit:detik` di WA, Trap, dan Syslog selaras (`TIMESTAMPTZ` UTC di DB, ditampilkan dalam `Asia/Jakarta` / configurable `APP_TIMEZONE`).
   - **Maintenance Window / Mute**: agar saat teknisi ganti SFP atau jadwal maintenance, grup WA tidak kebanjiran notifikasi palsu.
   - **Internal System Health Panel**: pantau status hidup `API`, `SNMP Worker`, `Trap Receiver`, `Syslog Collector`, `WA Gateway`, dan `PostgreSQL`.

---

## 2. Working Agreement untuk Claude Code

1. **Kerjakan hanya 1 fase / 1 task slice aktif.** Jangan lompat ke fase berikutnya tanpa persetujuan Reviewer.
2. **Jangan mengubah scope diam-diam.** Laporkan blocker/trade-off secara jujur.
3. **Tidak boleh meninggalkan placeholder palsu atau silent fallback.** Error eksplisit dan terlog dengan `tracing`.
4. **Keamanan default:** tidak ada secret hardcoded, kredensial SNMP & token WA tidak pernah masuk log/response API, semua query SQLx parameterized.
5. **Wajib verifikasi nyata.** Jalankan command build/clippy/test/typecheck dan lampirkan output asli (jika env belum terpasang, tandai jujur sebagai `PENDING`).
6. **Format laporan akhir tiap fase:**
   - Ringkasan perubahan (poin per poin)
   - Daftar file dibuat/diubah
   - Hasil verifikasi (pass / fail / pending env)
   - Risiko/TODO untuk Reviewer

---

## 3. Target Struktur Repositori

Gunakan **Cargo Workspace** agar API, Worker, Collector, dan Notifier berbagi model, crypto, dan query database:

```text
NMS/
├── CLAUDE.md                    # Instruksi singkat & konvensi repo untuk Claude Code
├── .env.example                 # Template env vars (tanpa secret asli)
├── .gitignore
├── Cargo.toml                   # Workspace root (Rust)
├── docker-compose.yml           # Dev stack (postgres, snmpsim, waha-mock/optional, api, worker, collector, frontend)
├── docker-compose.prod.yml      # Production stack (+ nginx reverse proxy)
├── Docs/
│   ├── Plan.Md                  # Draft awal v2.0 (dipertahankan sebagai referensi)
│   ├── CLAUDE_CODE_PLAN.md      # Rencana eksekusi & review gate (file ini)
│   └── PHASE0_SNMP_EVALUATION.md
├── crates/
│   ├── shared/                  # Domain types, config, AES-256-GCM crypto, AppError, DB helpers, timezone helper
│   ├── api/                     # Axum REST API + WebSocket server + auth/RBAC middleware
│   ├── worker/                  # Tokio SNMP poller, Optics DOM adapters, Link-Pair correlator, alert evaluator, WA outbox dispatcher
│   └── collector/               # Dedicated async SNMP Trap (UDP 1162/162) & Syslog (UDP/TCP 5514/514) receiver + batch writer
├── migrations/                  # SQLx PostgreSQL migrations (sequential)
├── frontend/                    # React + TypeScript + Vite + Tailwind + shadcn/ui (package manager: npm)
├── deploy/
│   ├── nginx/
│   └── docker/
└── scripts/
    └── snmp-spike/              # PoC evaluasi library SNMP (Phase 0)
```

---

## 4. Spesifikasi Teknis Pelengkap

### 4.1 Matriks OID SNMP & DOM/SFP

#### System Information (`Plan.Md`)
`sysDescr` (`1.3.6.1.2.1.1.1.0`), `sysObjectID` (`...1.2.0`), `sysUpTime` (`...1.3.0`), `sysContact` (`...1.4.0`), `sysName` (`...1.5.0`), `sysLocation` (`...1.6.0`).

#### Interface Inventory & Traffic (`IF-MIB` / `ifXTable` — MVP)
Utamakan counter **64-bit (`ifHC*`)**; fallback ke 32-bit hanya jika perangkat tidak mendukung `ifXTable`.
- `ifIndex`, `ifDescr`, `ifType`, `ifMtu`, `ifSpeed`, `ifPhysAddress`, `ifAdminStatus`, `ifOperStatus` (`1.3.6.1.2.1.2.2.1.*`)
- `ifInOctets`/`.10`, `ifOutOctets`/`.16`, `ifInDiscards`/`.13`, `ifOutDiscards`/`.19`, `ifInErrors`/`.14`, `ifOutErrors`/`.20`
- `ifName` (`1.3.6.1.2.1.31.1.1.1.1`), `ifHCInOctets` (`.6`), `ifHCOutOctets` (`.10`), `ifHighSpeed` (`.15`), `ifAlias` (`.18`)

#### SNMP Trap Standard (`LINK_DOWN` / `LINK_UP`)
- `linkDown`: `1.3.6.1.6.3.1.1.5.3` (varbind `ifIndex`, `ifAdminStatus`, `ifOperStatus`)
- `linkUp`: `1.3.6.1.6.3.1.1.5.4`

#### SFP / DOM / Redaman Optik (`OpticsAdapter` per vendor)
- Generic: `ENTITY-SENSOR-MIB` (`1.3.6.1.2.1.99.1.1.1`) + `ENTITY-MIB` (`1.3.6.1.2.1.47.1.1.1.1` untuk vendor/model/serial)
- MikroTik: `MIKROTIK-MIB` (`1.3.6.1.4.1.14988.1.1.19.1.1` — optical temp, voltage, TX bias, TX/RX power, wavelength)
- Cisco: `CISCO-ENTITY-SENSOR-MIB` (`1.3.6.1.4.1.9.9.91.1.1.1`)
- Vendor lain (Huawei, ZTE, Ruijie, Juniper, BDCOM, dll.): ditambahkan via trait `OpticsAdapter` setelah daftar switch nyata dikonfirmasi Owner.

### 4.2 Entitas Inti Database (PostgreSQL + SQLx)

1. `users` & `refresh_tokens` — auth Argon2id, role `admin | operator | viewer`, refresh token hash & revoke.
2. `pops` — data POP/site (`id`, `name`, `code`, `location`, `notes`), contoh: `POP Pamah`, `POP Mahadir`.
3. `devices` — inventori switch (`id`, `pop_id`, `name`, `hostname_or_ip`, `vendor`, `model`, `snmp_version`, `snmp_port`, `poll_interval_sec`, `enabled`, `status`, `consecutive_failures`, `maintenance_until`, `sys_*`, `last_polled_at`, `last_seen_at`).
4. `device_snmp_credentials` — terenkripsi `AES-256-GCM` (`community_enc`, `v3_*_enc`, `nonce_meta`).
5. `interfaces` — port & metadata SFP (`id`, `device_id`, `if_index`, `if_name`, `if_descr`, `if_alias`, `is_sfp`, `mac_address`, `speed_bps`, `admin_status`, `oper_status`, `is_monitored`, `last_state_change_at`, unique `(device_id, if_index)`).
6. `interface_optics` — snapshot SFP/DOM terbaru (`interface_id (pk)`, `sfp_vendor`, `sfp_part_number`, `sfp_serial`, `wavelength_nm`, `temperature_c`, `voltage_v`, `tx_bias_ma`, `tx_power_dbm`, `rx_power_dbm`, `rx_warn_low_dbm`, `rx_crit_low_dbm`, `is_supported`, `updated_at`).
7. `interface_optics_metrics` — time-series redaman (`interface_id`, `collected_at`, `temperature_c`, `voltage_v`, `tx_bias_ma`, `tx_power_dbm`, `rx_power_dbm`). Index: `(interface_id, collected_at DESC)`.
8. `interface_metrics` — traffic & errors (`interface_id`, `collected_at`, `rx_octets`, `tx_octets`, `rx_bps`, `tx_bps`, `rx_errors`, `tx_errors`, `rx_discards`, `tx_discards`, `oper_status`). Index: `(interface_id, collected_at DESC)`.
9. `device_metrics` — reachability, RTT, uptime, CPU/Mem opsional. Index: `(device_id, collected_at DESC)`.
10. `network_links` — **pasangan jalur antar POP/switch** (`id`, `name`, `a_device_id`, `a_interface_id`, `b_device_id`, `b_interface_id`, `status (up|down|degraded|unknown)`, `notify_mode (both_down_only|any_side_down)`, `down_since`, `last_state_change_at`, `flap_count_window`, `suppressed_until`, `maintenance_until`, `enabled`, unique pair constraints).
11. `alerts` — riwayat alert terdeduplikasi (`id`, `device_id`, `interface_id`, `link_id`, `rule_type`, `severity`, `status`, `message`, `dedup_key`, `triggered_at`, `acknowledged_by`, `acknowledged_at`, `resolved_at`).
12. `notification_channels` & `notification_outbox` — konfigurasi WA Group (token/endpoint terenkripsi!) + fallback Telegram, serta antrian pengiriman persistent (`id`, `channel_id`, `alert_id`, `payload_json`, `status (pending|sent|failed|dead)`, `attempts`, `next_retry_at`, `last_error`, `created_at`, `sent_at`).
13. `device_logs` — **Syslog terpusat** (`id`, `device_id (nullable)`, `source_ip`, `facility`, `severity (0-7)`, `hostname`, `app_name`, `message`, `source_timestamp`, `received_at`, `parsed_event_type (nullable)`). **Wajib** partisi harian/mingguan atau pruning otomatis + index `(device_id, received_at DESC)`, `(severity, received_at DESC)`, `(received_at DESC)`.
14. `system_heartbeats` — status hidup internal (`component`, `status`, `last_heartbeat_at`, `details_json`) untuk ditampilkan di dashboard.

### 4.3 Format Notifikasi WhatsApp Group Internal (Contoh Baku)

- **Link Down (Kedua Sisi Down — Instan)**:
  ```text
  [DOWN] Jalur POP Pamah -> POP Mahadir
  Status: DOWN (Kedua Sisi Terputus)
  Waktu: 2026-12-25 10:15:42 WIB
  Sisi A: SW-PAMAH-01 | sfp-sfpplus2 | DOWN | RX: -40.00 dBm (LOS)
  Sisi B: SW-MAHADIR-01 | sfp-sfpplus1 | DOWN | RX: -40.00 dBm (LOS)
  Trigger: SNMP Trap + Verified
  ```
- **Link Up (Kedua Sisi Kembali Up)**:
  ```text
  [UP] Jalur POP Pamah -> POP Mahadir
  Status: UP (Pulih)
  Waktu: 2026-12-25 10:21:08 WIB
  Durasi Down: 5m 26d
  Sisi A: SW-PAMAH-01 | sfp-sfpplus2 | UP | RX: -12.40 dBm
  Sisi B: SW-MAHADIR-01 | sfp-sfpplus1 | UP | RX: -13.10 dBm
  ```
- **Link Degraded (Hanya 1 Sisi Down — Opsional per Link)**:
  Menampilkan jelas sisi mana yang `DOWN` dan sisi mana yang masih `UP` (indikasi *1-core fiber* atau sisi lawan bermasalah).
- **Optical Warning / Critical**:
  `[OPTIC WARNING] POP Pamah - sfp-sfpplus2 | RX: -21.8 dBm (Batas: -20.0 dBm) | 2026-12-25 10:18:03 WIB`

### 4.4 Real-Time Event Bus (Tanpa Wajib Redis di MVP)
- Gunakan **PostgreSQL `LISTEN/NOTIFY`** pada channel `nms_events`:
  - `device.status`, `interface.status`, `interface.optics`, `link.status`, `alert.changed`, `syslog.new` (batch kecil / throttled ke WS agar ribuan log tidak membebani browser!), `system.heartbeat`.
- API server mendengarkan `nms_events` (dengan auto-reconnect) lalu mem-broadcast ke WebSocket client terautentikasi sesuai filter/subscription mereka.
- *Catatan*: Redis tetap **opsional** (Post-MVP) jika nanti butuh multi-replica horizontal scaling.

### 4.5 Aturan Kalkulasi & Baseline Keamanan
- **Bandwidth delta**: `delta_bytes * 8 / delta_seconds` (`delta_seconds > 0`). Reset ke `NULL` jika `sysUpTime` turun atau counter reset/wrap.
- **Availability anti-flapping**: device `down` setelah `N` gagal poll beruntun (default `3`), *namun* event **port/link trap** langsung memicu *instant verification poll* agar gangguan jalur tidak menunggu 3× interval polling!
- **Keamanan**:
  - Password `Argon2id`, short-lived Access JWT + rotated Refresh Token hashed di DB.
  - RBAC: `admin`, `operator`, `viewer`.
  - `AES-256-GCM` untuk kredensial SNMP **dan** secret/token WA Gateway/Telegram.
  - WebSocket auth via short-lived one-time ticket (`POST /api/v1/auth/ws-ticket`).
  - Syslog/Trap receiver: whitelist CIDR / validasi IP sumber (configurable) + rate limit ketat.

---

## 5. Rencana Fase Eksekusi (Claude Code)

### Phase 0 — Repository Bootstrap & SNMP Library Spike (Go/No-Go)
- **In Scope**: `git init`, `.gitignore`, `.env.example` (termasuk WA, Telegram fallback, Syslog/Trap ports, `APP_TIMEZONE=Asia/Jakarta`), `CLAUDE.md`, `Docs/PHASE0_SNMP_EVALUATION.md` (`snmp2` vs `async-snmp` vs `rasn-snmp`, termasuk dukungan **SNMP Trap receiver** & **DOM/SFP OIDs**), dan scaffold `scripts/snmp-spike/`.
- **Blocker Env**: butuh `rustc`/`cargo`/`docker` untuk uji runtime Gate 0 (sampai terpasang, tandai jujur sebagai `PENDING`).
- **Review Gate 0**: Rekomendasi Go/No-Go library SNMP client **dan** SNMP Trap receiver.

### Phase 1 — Cargo Workspace, Config & Database Foundation
- **In Scope**: Cargo workspace (`shared`, `api`, `worker`, `collector`), typed config + timezone helper, `AES-256-GCM` crypto + unit tests, seluruh migrasi SQLx Section 4.2 (`pops`, `devices`, `interfaces`, `interface_optics*`, `interface_metrics`, `device_metrics`, `network_links`, `alerts`, `notification_*`, `device_logs` partitioned/retention-ready, `system_heartbeats`), `docker-compose.yml` dev stack, endpoint `GET /api/v1/health`.
- **Review Gate 1**: Constraint/index benar, migrasi up dari DB kosong bersih, crypto tests pass, `clippy -D warnings` bersih.

### Phase 2 — Auth, RBAC, POP/Device Inventory & Link-Pair Mapping API
- **In Scope**: Auth (login/refresh/logout/me/ws-ticket), seed admin CLI, RBAC middleware, CRUD `pops`, CRUD `devices` + encrypted SNMP credentials + `POST /devices/:id/test-snmp`, CRUD `network_links` (mapping `POP A port X <-> POP B port Y` dengan validasi tidak self-loop / tidak duplicate interface), maintenance mute endpoints, User management (`admin`).
- **Review Gate 2**: RBAC ketat, kredensial terenkripsi & masked di response, validasi link-pair kokoh.

### Phase 3 — Collector (SNMP Trap + Syslog) & Real-Time Link Event Pipeline
- **In Scope**: Crate `crates/collector`:
  - **SNMP Trap Receiver** (v2c/v3, parse `linkDown`/`linkUp` + varbind `ifIndex`).
  - **Syslog Receiver** (UDP & TCP RFC 3164/5424, parse severity/facility/hostname/message + opsional parser pattern event interface per vendor).
  - Bounded channel (`mpsc`) + **batch insert** ke `device_logs` + **per-device rate limiting** (anti log storm) + `NOTIFY nms_events` untuk event instan & throttled live log tail.
  - Heartbeat writer ke `system_heartbeats`.
- **Review Gate 3**: Stress test simulasi *log storm* tidak menjatuhkan DB/CPU, trap `linkDown`/`linkUp` terbaca < 1 detik dengan timestamp akurat.

### Phase 4 — Monitoring Worker, SFP/DOM Optics & Link-Pair Correlator
- **In Scope**: Crate `crates/worker`:
  - Scheduled polling (`Semaphore` bounded concurrency) + **targeted instant verification poll** saat menerima event trap/syslog dari collector.
  - `IF-MIB`/`ifXTable` 64-bit traffic & errors delta calculator (guard reboot/wrap).
  - **`OpticsAdapter` trait** (minimal Generic `ENTITY-SENSOR-MIB` + 1–2 vendor prioritas Owner, mis. MikroTik/Cisco) → isi `interface_optics` & `interface_optics_metrics` + optical threshold alerts.
  - **`LinkPairCorrelator` state machine** (`UP` / `DOWN` / `DEGRADED` / `UNKNOWN`, anti-flapping, maintenance mute, flap counter suppression).
  - Menulis alert & pesan ke `notification_outbox` dalam satu transaksi DB.
- **Review Gate 4**: Unit test lengkap untuk semua skenario `POP Pamah -> POP Mahadir` (keduanya down → 1 notif `DOWN` detik presisi; 1 sisi down → `DEGRADED`; keduanya up → 1 notif `UP` + durasi; flapping → suppression; maintenance → muted; switch B unreachable).

### Phase 5 — WhatsApp Group Notifier & Fallback Dispatcher
- **In Scope**: Task/module dispatcher di `crates/worker` yang memproses `notification_outbox`:
  - `WhatsappProvider` trait + 1 implementasi aktif sesuai pilihan Owner (mis. `WAHA` / `Evolution API` / `Fonnte`), plus opsional `TelegramProvider` fallback.
  - Retry + exponential backoff + rate limit per grup + dead-letter handling (`dead` status terlihat di dashboard).
  - Endpoint API kelola `notification_channels`, tombol `POST /api/v1/notifications/test`, dan log riwayat outbox + WA Gateway health status.
- **Review Gate 5**: Pengiriman pesan `DOWN`/`UP` ke group WA internal teruji end-to-end dengan timestamp `HH:mm:ss WIB`; saat gateway dimatikan sementara, pesan antre di outbox dan terkirim otomatis saat gateway hidup kembali (zero message loss).

### Phase 6 — Monitoring, SFP, Centralized Logs & Real-Time WebSocket API
- **In Scope**:
  - `GET /api/v1/dashboard/summary` (status POP, link up/down/degraded, active alerts, optical warnings, internal system health).
  - Endpoints `links`, `devices/:id/interfaces`, `interfaces/:id/optics` (snapshot + tren historis redaman `dBm`), `interfaces/:id/metrics`, `alerts` (ack/resolve), `logs` (search, filter device/POP/severity/time, pagination cursor/limit ketat).
  - WebSocket `/api/v1/ws` (ticket auth, auto-reconnect `LISTEN nms_events`, subscription topik: `dashboard`, `links`, `alerts`, `logs`).
  - Retention & partition pruning job (`interface_metrics`, `interface_optics_metrics`, `device_logs`).
- **Review Gate 6**: Semua query list/log ber-index & bounded, tidak ada WS broadcast banjir saat log storm.

### Phase 7 — Frontend NOC Dashboard (React + TypeScript + Vite)
- **In Scope** (package manager: `npm`):
  1. **NOC Realtime Dashboard**: status link antar POP (live card hijau/kuning/merah), KPI device/alert, status WA Gateway & Collector heartbeat, live event ticker.
  2. **Link-Pair Monitoring**: daftar & form mapping jalur antar POP (`POP Pamah -> POP Mahadir`), status kedua sisi side-by-side, riwayat downtime + durasi.
  3. **Device, Port & SFP/Redaman View**: status port admin/oper, error/drops, panel **SFP DOM** (vendor, serial, temp, voltage, TX/RX power `dBm` dengan indikator warna aman/warning/kritis) + **grafik tren redaman & traffic** (Recharts).
  4. **Centralized Log Viewer**: *live tail* real-time semua perangkat (pause/resume, filter POP/device/severity/search, auto-scroll).
  5. **Alerts & Notification History**: ack/resolve, riwayat kirim WA (sent/pending/failed), test kirim WA.
  6. **Settings & Users (admin)**: POP, device SNMP v2c/v3, WA Group channel, maintenance window, users/roles.
- **Review Gate 7**: `tsc --noEmit`, `npm run lint`, `npm run build` pass; uji alur end-to-end live update tanpa refresh.

### Phase 8 — Hardening, E2E Test & Production Deployment
- **In Scope**: Multi-stage Dockerfiles (`api`, `worker`, `collector`, `frontend`), `docker-compose.prod.yml`, Nginx (REST + WS upgrade + security headers), NTP sync checklist, rate limit, backup/restore Postgres, E2E smoke test lengkap, `Docs/DEPLOYMENT.md`.
- **Review Gate 8 (Release Readiness)**: Security checklist, non-root containers, zero critical/high issue.

### Post-MVP Enhancements (Opsional Lanjutan)
- Topology canvas interaktif otomatis (LLDP/CDP auto-discovery)
- Multi-vendor CPU/Mem adapters tambahan
- Laporan SLA ketersediaan jalur bulanan (PDF/CSV)
- External dead-man heartbeat monitor (untuk tahu jika server NMS sendiri mati)
- Redis scale-out untuk multi-replica

---

## 6. Definition of Done & Checklist Reviewer

- [ ] Scope sesuai fase aktif.
- [ ] Format, lint/clippy (`-D warnings`), dan typecheck bersih.
- [ ] Test relevan ditambahkan & benar-benar dijalankan (output nyata).
- [ ] Tidak ada secret/kredensial SNMP/token WA di log, response API, atau commit.
- [ ] Timestamp disimpan UTC `TIMESTAMPTZ` dan ditampilkan akurat dengan timezone (`HH:mm:ss WIB`).
- [ ] Tidak ada unwrap/expect liar di production path Rust.
- [ ] Backpressure, timeout, rate limit, dan retry ada pada semua jalur eksternal (SNMP, Syslog, Trap, WA).

---

## 7. Keputusan Terbuka untuk Owner (Sebelum Coding Berjalan)

1. **Gateway WhatsApp yang diinginkan**: self-hosted di server sendiri (**WAHA / Evolution API**) atau provider berlangganan (**Fonnte / Wablas**)? Dan mau aktifkan **Telegram Bot fallback**?
2. **Merek/tipe switch utama & SFP** yang akan dimonitor pertama kali (mis. MikroTik, Cisco, Ruijie, Huawei, ZTE, BDCOM, Aruba, Juniper) — menentukan prioritas `OpticsAdapter` & parser syslog.
3. **Mode notifikasi Link-Pair**:
   - Hanya kirim WA saat **keduanya down / keduanya up**, ATAU
   - Juga kirim peringatan terpisah (`DEGRADED`) jika **salah satu sisi** saja down? *(Rekomendasi: keduanya down = `[DOWN]` kritis, 1 sisi down = `[DEGRADED]` warning, configurable per link).*
4. **Retensi data**: default 30 hari metrics traffic/redaman + 14–30 hari syslog mentah sudah cukup? (Sesuaikan dengan kapasitas disk server).
5. **Resolusi eksekusi Phase 0**: recharge/ganti provider **Claude Code** dulu (Opsi A) atau izinkan Antigravity mengerjakan bootstrap Phase 0 langsung (Opsi B)?
