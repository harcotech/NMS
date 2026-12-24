# Deployment produksi

Target: satu VM Ubuntu dengan Docker Engine dan plugin Compose. Yang terbuka hanya port 80 dan 443.

> **Sebelum dipakai di produksi:** uji ke minimal satu switch nyata. Sampai sekarang sistem ini hanya diuji ke
> simulator net-snmp.

## 1. Pasang

Satu skrip mengurus semuanya: Docker, rahasia, sertifikat Let's Encrypt, database, akun admin, dan backup harian.
Butuh Ubuntu 20.04 ke atas, RAM ditambah swap 2 GB, ruang kosong 8 GB, dan DNS domain yang mengarah ke server.

```sh
curl -fsSLO https://raw.githubusercontent.com/harcotech/NMS/main/deploy.sh
sudo bash deploy.sh
```

Domainnya `nms.harco.web.id`; untuk domain lain: `sudo NMS_DOMAIN=nms.contoh.id bash deploy.sh`.

- Pemasangan ada di `/opt/nms`. **Simpan salinan `/opt/nms/.env` di luar server.** Tanpa `SNMP_CRYPTO_KEY` di
  dalamnya, kredensial SNMP di backup tidak bisa dibuka.
- Container hanya terbuka di `127.0.0.1:18080` dan `127.0.0.1:18443`. Nginx milik server melayani domainnya lewat
  `/etc/nginx/sites-enabled/zz-nms.conf`, jadi situs lain di server itu tetap berjalan. Program lain di port 80/443 tidak didukung.
- Bila konfigurasi Nginx ditolak, skrip mengembalikan yang lama. Skrip berhenti bila domainnya sudah diatur situs lain.
- **Server yang juga menjadi router, VPN, atau hypervisor:** Docker mengubah aturan firewall `FORWARD` dan bisa memutus
  lalu lintas yang diteruskan. Skrip meminta konfirmasi sebelum memasang Docker di server seperti itu.
- Sertifikat diperpanjang otomatis oleh certbot.
- Build dibatasi pada RAM yang sedang kosong dikurangi 300 MB, dengan prioritas CPU rendah, supaya aplikasi lain di
  server tidak terganggu. Skrip berhenti sebelum build bila memori kosong kurang.

## 2. Perbarui

```sh
sudo bash /opt/nms/deploy.sh
```

Database dicadangkan dulu, lalu versi terbaru dibangun dan migrasi diterapkan. Halaman terputus sebentar saat container
diganti.

## 3. Operasional

Jalankan dari `/opt/nms`, diawali `sudo docker compose`. Jangan menambahkan `-f`: berkas compose yang dipakai diatur
`COMPOSE_FILE` di `.env`.

| Kebutuhan | Perintah |
| --- | --- |
| Status | `ps` |
| Log | `logs -f api worker` |
| Berhenti | `stop` |
| Terapkan perubahan `.env` | `up -d --wait` |

Nilai opsional di `.env`: `SNMP_MAX_CONCURRENCY`, `SNMP_TIMEOUT_MS`, `SNMP_MAX_RETRIES`, `METRICS_RETENTION_DAYS`,
`RUST_LOG`.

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

Terapkan dengan `sudo docker compose up -d --wait`, lalu kirim pesan uji:

```sh
sudo docker compose exec worker nms-worker test-notify
```

- Alert yang muncul berdekatan digabung menjadi satu pesan. Alert yang sudah diakui sebelum terkirim dilewati.
- Bila WAHA mati, pengiriman diulang dengan jeda sampai 5 menit; alert yang lebih tua dari 1 hari dilewati.
- Kegagalan hanya tampak di log worker. Penyebab yang umum: sesi WAHA belum `WORKING`, API key salah, atau nomor NMS
  bukan anggota grup.
- WAHA adalah jalur tidak resmi, jadi nomornya bisa diblokir WhatsApp. Pakai nomor khusus, bukan nomor utama bisnis.
- Dengan `http://`, API key lewat tanpa enkripsi. Pakai `https://` bila WAHA berada di luar jaringan sendiri.

### Backup

Tiap hari pukul 02.30 ke `/opt/nms/backups`, disimpan 14 hari. Salin hasilnya ke luar server. Untuk mencadangkan sekarang:

```sh
sudo bash /opt/nms/deploy.sh backup
```

### Restore

Ini **mengganti seluruh isi database**. Pakai `.env` dengan `SNMP_CRYPTO_KEY` yang sama seperti saat backup dibuat.

```sh
sudo docker compose stop api worker
sudo docker compose exec -T postgres dropdb -U nms --maintenance-db postgres nms
sudo docker compose exec -T postgres createdb -U nms --maintenance-db postgres nms
sudo docker compose exec -T postgres pg_restore -U nms -d nms --exit-on-error < backups/NAMA.dump
sudo docker compose up -d --wait
```

### Masalah umum

- **`api` atau `worker` tidak mau mulai:** log menyebut nama variabel yang kosong atau salah.
- **Sertifikat gagal dibuat:** DNS belum mengarah ke server, atau port 80 tertutup firewall.
- **`frontend` terus mulai ulang:** sertifikat tidak ada atau tidak terbaca uid 101.
- **Semua perangkat down:** periksa rute dan firewall UDP 161 dari server ke switch, dan izin alamat server di switch.
- **429 saat login:** 10 percobaan per menit untuk tiap alamat; tunggu satu menit.

## 4. Uji menyeluruh

`deploy/smoke/run.sh` membangun semua image dan menguji stack lengkap dengan simulator, memakai proyek serta volume
sementara (`nms-smoke`) di port 18080 dan 18443. Data produksi tidak tersentuh.
