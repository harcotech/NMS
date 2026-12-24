# Deployment produksi

Target: satu VM Ubuntu dengan Docker Engine dan plugin Compose. Yang terbuka hanya port 80 dan 443.

> **Sebelum dipakai di produksi:** uji ke minimal satu switch nyata. Sampai sekarang sistem ini hanya diuji ke
> simulator net-snmp.

## 1. Siapkan

Letakkan repo di `/opt/nms`, lalu buat `/opt/nms/.env`:

```sh
cd /opt/nms
umask 077
cat > .env <<ISI
POSTGRES_PASSWORD=$(openssl rand -hex 24)
JWT_SECRET=$(openssl rand -hex 32)
SNMP_CRYPTO_KEY=$(openssl rand -base64 32)
ISI
```

**Simpan salinan `SNMP_CRYPTO_KEY` di luar server.** Tanpa kunci itu, kredensial SNMP di backup tidak bisa dibuka.

Nilai opsional: `HTTP_PORT`, `HTTPS_PORT`, `TLS_DIR`, `SNMP_MAX_CONCURRENCY`, `SNMP_TIMEOUT_MS`, `SNMP_MAX_RETRIES`,
`METRICS_RETENTION_DAYS`, `RUST_LOG`.

## 2. Sertifikat

Aplikasi hanya melayani HTTPS. Nginx membaca `deploy/certs/fullchain.pem` dan `privkey.pem` sebagai uid 101. Buat dulu
sertifikat sementara supaya Nginx bisa dijalankan:

```sh
sudo mkdir -p deploy/certs deploy/acme
sudo openssl req -x509 -newkey rsa:2048 -nodes -days 30 -subj "/CN=nms.contoh.id" \
  -keyout deploy/certs/privkey.pem -out deploy/certs/fullchain.pem
sudo chown -R root:101 deploy/certs && sudo chmod 750 deploy/certs && sudo chmod 640 deploy/certs/*.pem
```

- **Domain publik:** setelah stack berjalan (langkah 3), terbitkan sertifikat Let's Encrypt. Perpanjangannya otomatis.

  ```sh
  sudo certbot certonly --webroot -w /opt/nms/deploy/acme -d nms.contoh.id \
    --deploy-hook "bash /opt/nms/deploy/certbot-hook.sh"
  ```

- **Jaringan internal:** ganti kedua berkas dengan sertifikat dari CA internal, lalu
  `docker compose -f docker-compose.prod.yml exec frontend nginx -s reload`.

## 3. Jalankan

```sh
docker compose -f docker-compose.prod.yml up -d --build --wait
docker compose -f docker-compose.prod.yml exec api nms-api create-admin USERNAME EMAIL
```

Migrasi database berjalan otomatis sebelum API dan worker. Build pertama butuh RAM sekitar 2 GB; untuk server kecil,
tambahkan `--build-arg CARGO_BUILD_JOBS=1` pada `docker compose build`.

Bila di depan stack ini ada proxy lain, semua klien terlihat berasal dari satu alamat dan berbagi batas login. Atur
`set_real_ip_from` dan `real_ip_header` di `deploy/nginx/nms.conf` khusus untuk alamat proxy itu.

## 4. Operasional

| Kebutuhan | Perintah (setelah `docker compose -f docker-compose.prod.yml`) |
| --- | --- |
| Status | `ps` |
| Log | `logs -f api worker` |
| Berhenti | `stop` |
| Versi baru | `up -d --build --wait` setelah `git pull` dan backup |

Jalankan tepat satu `worker` dan satu `api`. Dua worker mencatat sampel dobel; tiket WebSocket dan batas percobaan
login hanya ada di memori satu proses API.

### Notifikasi WhatsApp

Alert dikirim lewat server [WAHA](https://waha.devlike.pro) milik sendiri. Isi di `.env`:

```sh
WAHA_URL=http://192.168.1.10:3000
WAHA_API_KEY=...
WAHA_SESSION=default
WAHA_CHAT_IDS=6281234567890,120363000000000000@g.us
WAHA_MIN_SEVERITY=critical
```

Terapkan dengan `up -d`, lalu kirim pesan uji:

```sh
docker compose -f docker-compose.prod.yml exec worker nms-worker test-notify
```

- Alert yang muncul berdekatan digabung menjadi satu pesan. Alert yang sudah diakui sebelum terkirim dilewati.
- Bila WAHA mati, pengiriman diulang dengan jeda sampai 5 menit; alert yang lebih tua dari 1 hari dilewati.
- Kegagalan hanya tampak di log worker. Penyebab yang umum: sesi WAHA belum `WORKING`, API key salah, atau nomor NMS
  bukan anggota grup.
- WAHA adalah jalur tidak resmi, jadi nomornya bisa diblokir WhatsApp. Pakai nomor khusus, bukan nomor utama bisnis.
- Dengan `http://`, API key lewat tanpa enkripsi. Pakai `https://` bila WAHA berada di luar jaringan sendiri.

### Backup

```sh
umask 077; mkdir -p backups
docker compose -f docker-compose.prod.yml exec -T postgres pg_dump -U nms -Fc nms > backups/nms-$(date +%F).dump
```

Jadwalkan lewat cron dan salin hasilnya ke luar server.

### Restore

Ini **mengganti seluruh isi database**. Pakai `.env` dengan `SNMP_CRYPTO_KEY` yang sama seperti saat backup dibuat.

```sh
docker compose -f docker-compose.prod.yml stop api worker
docker compose -f docker-compose.prod.yml exec -T postgres dropdb -U nms --maintenance-db postgres nms
docker compose -f docker-compose.prod.yml exec -T postgres createdb -U nms --maintenance-db postgres nms
docker compose -f docker-compose.prod.yml exec -T postgres pg_restore -U nms -d nms --exit-on-error < backups/NAMA.dump
docker compose -f docker-compose.prod.yml up -d --wait
```

### Masalah umum

- **`api` atau `worker` tidak mau mulai:** log menyebut nama variabel yang kosong atau salah.
- **`frontend` terus mulai ulang:** sertifikat tidak ada atau tidak terbaca uid 101.
- **Semua perangkat down:** periksa rute dan firewall UDP 161 dari server ke switch, dan izin alamat server di switch.
- **429 saat login:** 10 percobaan per menit untuk tiap alamat; tunggu satu menit.

## 5. Uji menyeluruh

`deploy/smoke/run.sh` membangun semua image dan menguji stack lengkap dengan simulator, memakai proyek serta volume
sementara (`nms-smoke`) di port 18080 dan 18443. Data produksi tidak tersentuh.
