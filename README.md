# NMS

Aplikasi web untuk memantau switch lewat SNMP v2c dan v3: status, trafik tiap port, alert, dan laporan ketersediaan.

**Belum pernah diuji ke switch nyata**, baru ke simulator net-snmp. Uji dulu sebelum dipakai di produksi.

## Menjalankan di komputer ini

Docker Desktop harus terbuka dan `.env` sudah diisi (contohnya di `.env.example`). Dari folder ini, jalankan berurutan;
API, worker, dan `run dev` masing-masing butuh terminal sendiri:

```powershell
docker compose up -d --wait postgres
cargo run -p nms-api -- migrate
cargo run -p nms-api
cargo run -p nms-worker
npm --prefix frontend install
npm --prefix frontend run dev
```

Buka <http://localhost:5173>. Akun admin dibuat dengan
`cargo run -p nms-api -- create-admin USERNAME EMAIL`; password diminta setelahnya.

## Dokumen

- [Deployment, backup, dan restore](Docs/DEPLOYMENT.md)
- [Kontrak API dan WebSocket](Docs/api.md)
- [Rencana](Docs/CLAUDE_CODE_PLAN.md) dan laporan tiap fase di `Docs/phase-*-report.md`

## Uji

```sh
cargo test --workspace
npm --prefix frontend test
deploy/smoke/run.sh   # stack produksi lengkap, lewat Git Bash atau Linux
```
