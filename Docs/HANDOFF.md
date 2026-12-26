# HANDOFF.md — Papan Sinkronisasi Antigravity ↔ Claude

Dokumen bersama untuk serah-terima task, laporan eksekutor, dan hasil review.
**Aturan:** baca [CLAUDE.md](../CLAUDE.md) dan [AGENTS.md](../AGENTS.md) sebelum mengubah file ini. Jangan pernah menulis secret/token/password/isi `.env` di sini.

## Status Saat Ini

- **Repo**: `c:\laragon\www\NMS`
- **Commit terakhir**: `29f83de` (*Kenali sesi VPN MikroTik berakhiran -1 sebagai sambungan ulang*)
- **Working tree**: ada perubahan uncommitted terkait **role `technician`** (`migrations/0019_technician_role.sql`, `crates/api/src/{auth,lib,monitoring,users}.rs`, `frontend/src/pages/technician.tsx`, dll.).
- **Task Aktif**: *(Belum ada task `READY` yang disetujui — lihat Antrean di bawah).*

### Status Alur
`PROPOSED` → `READY` → `IN_PROGRESS` → `IN_REVIEW` → `CHANGES_REQUESTED` / `APPROVED` → `DONE`

---

## Task Aktif

*(Kosong — salin Template di bagian bawah saat Owner menetapkan task berikutnya.)*

---

## Antrean / Temuan Terbuka

### Q1 — Review perubahan uncommitted: role `technician`
- **Status**: `IN_REVIEW` (menunggu perintah Owner ke Antigravity untuk review `git diff`)
- **Ringkasan**: `migrations/0019_technician_role.sql`, API (`auth.rs`, `lib.rs`, `monitoring.rs`, `users.rs`, `tests/technician.rs`), UI (`technician.tsx`, `technician.test.tsx`, `App.tsx`, `layout.tsx`, `noc.tsx`, `dashboard.tsx`, `users.tsx`), dan `Docs/api.md`.

### Q2 — Bug alert tidak muncul untuk interface dinamis yang dipantau (`<ovpn-SERVER300>`)
- **Status**: `PROPOSED` (menunggu konfirmasi Owner untuk diubah ke `READY`)
- **Bukti**:
  - Aturan default `interface_down` aktif di `migrations/0005_default_alert_rules.sql` (`warning`).
  - Di `crates/worker/src/store.rs` (`interfaces()`), baris `if sample.oper_status == Some(NOT_PRESENT) && (is_dynamic(sample) || replaced()) { continue; }` melewati **semua** interface dinamis (`<ovpn-*>`, `<l2tp-*>`, `<pppoe-*>`) yang berstatus `6 (NOT_PRESENT)`, walaupun `is_monitored = true` dan **belum** digantikan `ifIndex` baru yang aktif.
  - Periksa juga query auto-resolve `NOT (dedup_key = ANY($2))` di baris bawah `interfaces()` agar alert interface yang hilang dari tabel SNMP saat putus tidak langsung ter-resolve sendiri.
- **Acceptance Criteria**:
  1. Interface dinamis dengan `is_monitored = true` dan `NOT_PRESENT` (yang **tidak** `replaced()` oleh interface aktif bernama sama) memicu alert `interface_down`.
  2. Bila `replaced()` bernilai `true` (reconnect dengan `ifIndex` baru yang `Up`), tidak muncul alert duplikat dan alert lama auto-resolve.
  3. Interface dinamis dengan `is_monitored = false` tetap tidak memicu alert.
  4. Unit/integration test ditambahkan untuk ketiga skenario di atas.
  5. `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` pass.

---

## Riwayat Singkat

| Tanggal | Task | Status | Catatan |
| --- | --- | --- | --- |
| 2026-12-26 | Setup sinkronisasi `AGENTS.md` + `Docs/HANDOFF.md` | `DONE` | Dibuat atas perintah Owner sebagai papan handoff bersama. |

---

## Template Task (Salin ke Bagian "Task Aktif")

```markdown
### [TASK-ID] Judul singkat
- **Status**: `READY`
- **Owner**: Antigravity (Reviewer) → Claude (Executor)
- **Scope (In)**:
  - ...
- **Out of Scope**:
  - ...
- **Acceptance Criteria**:
  - [ ] ...
- **Verifikasi Wajib**:
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `npm --prefix frontend run typecheck && npm --prefix frontend run lint && npm --prefix frontend run build && npm --prefix frontend test`

#### Laporan Eksekutor (diisi Claude)
- **Ringkasan perubahan**:
- **Daftar file dibuat/diubah**:
- **Hasil verifikasi**: (`PASS` / `FAIL` / `PENDING` + ringkasan output nyata)
- **Risiko / TODO**:

#### Hasil Review (diisi Antigravity)
- **Verdict**: `APPROVED` / `CHANGES_REQUESTED`
- **Temuan**:
- **Catatan tindak lanjut**:
```
