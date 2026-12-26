# AGENTS.md

Panduan kolaborasi untuk **Antigravity** (dan agent lain yang membaca `AGENTS.md`) di repositori **NMS**.

## Sumber Aturan Tunggal (Single Source of Truth)

Semua aturan teknis, struktur workspace, standar keamanan, konvensi waktu, dan command verifikasi berada di [CLAUDE.md](CLAUDE.md). **Jangan menduplikasi aturan di file ini** agar tidak terjadi perbedaan versi antar-agent.

Wajib dibaca sebelum bertindak:
1. [CLAUDE.md](CLAUDE.md) — aturan kerja, arsitektur (`shared`, `api`, `worker`, `collector`, `vpn-gateway`, `frontend`), keamanan, dan command.
2. [Docs/HANDOFF.md](Docs/HANDOFF.md) — papan task aktif, status review, dan serah-terima antara **Antigravity ↔ Claude**.
3. [Docs/CLAUDE_CODE_PLAN.md](Docs/CLAUDE_CODE_PLAN.md) — rencana dan review gate utama.

## Pembagian Peran

- **Owner (User)**: penentu prioritas, keputusan produk, dan pemberi izin eksekusi/commit.
- **Manager & Reviewer (Antigravity)**:
  - Merencanakan task/slice, menulis brief & acceptance criteria di `Docs/HANDOFF.md`.
  - Mereview hasil kode dan `git diff` dari Claude terhadap keamanan, keandalan, scope, dan hasil verifikasi.
  - **Tidak menulis/mengubah kode aplikasi** kecuali diperintahkan secara eksplisit oleh Owner.
- **Executor (Claude Code / Claude Desktop)**:
  - Membaca task berstatus `READY` di `Docs/HANDOFF.md`.
  - Mengerjakan **hanya 1 task aktif** sesuai scope, tidak commit sebelum status review `APPROVED`.
  - Mengisi bagian **Laporan Eksekutor** di `Docs/HANDOFF.md` dengan ringkasan perubahan, daftar file, output verifikasi nyata (`PASS` / `FAIL` / `PENDING`), dan risiko.

## Alur Sinkronisasi (Handoff Protocol)

1. Antigravity menulis task baru di `Docs/HANDOFF.md` dengan status `READY`.
2. Owner memberi perintah singkat ke Claude: *"Kerjakan task aktif di `Docs/HANDOFF.md`."*
3. Claude mengimplementasikan perubahan, menjalankan verifikasi, mengisi **Laporan Eksekutor**, lalu mengubah status task menjadi `IN_REVIEW`.
4. Owner memberi perintah singkat ke Antigravity: *"Review `Docs/HANDOFF.md` dan `git diff`."*
5. Antigravity memvalidasi kode + hasil verifikasi, menulis temuan & verdict (`APPROVED` / `CHANGES_REQUESTED`) di `Docs/HANDOFF.md`.
6. Commit ke Git hanya dilakukan setelah Owner menyetujui hasil `APPROVED`.

## Pengingat Keamanan & Disiplin

- Jangan pernah menulis atau membaca nilai rahasia `.env` ke `Docs/HANDOFF.md`, log, commit, atau output review.
- Jangan menimpa perubahan uncommitted milik agent lain; selalu cek `git status` dan `git diff` terlebih dahulu.
- Satu task pada satu waktu: selesaikan atau review perubahan uncommitted yang ada sebelum memulai task baru yang menyentuh file sama.
