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

Database dicadangkan dulu, lalu versi terbaru dibangun dan migrasi diterapkan. Image dasar dan PostgreSQL 17 ikut ditarik ke
rilis perbaikan terbaru, jadi jalankan ini minimal sebulan sekali walau tidak ada fitur baru. Halaman terputus sebentar saat
container diganti.

### Kembali ke versi sebelumnya

Migrasi hanya berjalan maju, jadi versi lama butuh backup yang dibuat sebelum pembaruan. **Data setelah backup itu hilang.**

1. Catat versi sebelum memperbarui: `git -C /opt/nms log --oneline -1`.
2. Pilih backup terakhir dari versi itu di `/opt/nms/backups`.
3. Dari `/opt/nms`, kembalikan kodenya dan bangun ulang:

   ```sh
   sudo git checkout VERSI
   sudo docker compose build --build-arg CARGO_BUILD_JOBS=1
   ```

   Build ini tidak dibatasi RAM-nya seperti di `deploy.sh`; lakukan saat sepi.
4. Ikuti langkah **Restore** di bawah dengan backup tadi.
5. Untuk kembali ke versi terbaru nanti: `sudo git checkout main`, lalu `sudo bash /opt/nms/deploy.sh`.

## 3. Operasional

Jalankan dari `/opt/nms`, diawali `sudo docker compose`. Jangan menambahkan `-f`: berkas compose yang dipakai diatur
`COMPOSE_FILE` di `.env`.

| Kebutuhan | Perintah |
| --- | --- |
| Status | `ps` |
| Log | `logs -f api worker collector` |
| Berhenti | `stop` |
| Terapkan perubahan `.env` | `up -d --wait` |

Nilai opsional di `.env`: `SNMP_MAX_CONCURRENCY`, `SNMP_TIMEOUT_MS`, `SNMP_MAX_RETRIES`, `METRICS_RETENTION_DAYS`,
`RUST_LOG`.

Jalankan tepat satu `worker` dan satu `api`. Dua worker mencatat sampel dobel; tiket WebSocket dan batas percobaan
login hanya ada di memori satu proses API.

### Jam

Jam server menentukan waktu gangguan di pesan WhatsApp. Periksa di server; `System clock synchronized` harus `yes`:

```sh
timedatectl
```

Kalau `no`, jalankan `sudo timedatectl set-ntp true`. Aktifkan juga NTP di setiap switch dan router supaya jam di isi
log cocok. NMS tetap memakai jam server untuk urutan log, jadi jam switch yang salah tidak mengacaukan urutannya.

### Notifikasi WhatsApp

Pesan dikirim lewat server [WAHA](https://waha.devlike.pro) milik sendiri. Isi di `.env`:

```sh
WA_BASE_URL=http://192.168.1.10:3000
WA_API_KEY=...
WA_SESSION=default
WA_GROUP_ID=120363000000000000@g.us
WA_MIN_SEVERITY=critical
```

Terapkan dengan `sudo docker compose up -d --wait`, lalu kirim pesan uji:

```sh
sudo docker compose exec worker nms-worker test-notify
```

- Beberapa grup atau nomor dipisahkan dengan koma. Nama lama (`WAHA_URL`, `WAHA_CHAT_IDS`, dan seterusnya) masih dibaca.
- Gangguan dikirim saat itu juga. Pesan berikutnya ke grup yang sama berjarak minimal 3 detik, dan yang masuk selama jeda
  digabung.
- Bila gateway mati, pesan tetap di antrean dan diulang paling lama tiap menit, kira-kira selama sehari. Setelah itu
  berstatus `dead` dan bisa dikirim ulang lewat menu Notifikasi. Alert yang diakui sebelum masuk antrean tidak dikirim.
- Dashboard menampilkan peringatan bila sesi WhatsApp terputus atau ada pesan yang gagal. Penyebab lengkapnya ada di
  `GET /notifications/outbox` dan log worker.
- **Cadangan Telegram:** isi `TELEGRAM_BOT_TOKEN` dan `TELEGRAM_CHAT_ID`. Dipakai setelah WhatsApp gagal dua kali.
- WAHA adalah jalur tidak resmi, jadi nomornya bisa diblokir WhatsApp. Pakai nomor khusus, bukan nomor utama bisnis.
- Dengan `http://`, API key lewat tanpa enkripsi. Pakai `https://` bila WAHA berada di luar jaringan sendiri.

### Jalur antar-switch dan redaman SFP

- Laporan port putus dari `collector` langsung diperiksa ulang ke kedua switch. Tanpa collector, perubahan baru diketahui
  pada polling berikutnya.
- Alert jalur berada di tingkat `critical`, jadi ikut terkirim ke WhatsApp.
- SFP dibaca tiap 5 menit. Batas redaman kosong sampai diatur per port lewat menu Redaman, tombol **Atur batas**.
  Pakai angka sensitivitas dari datasheet SFP.

### Trap dan syslog dari switch

`collector` menerima SNMP trap (UDP 162) dan syslog (UDP dan TCP 514). Bawaannya mati. Isi di `.env`:

```sh
COMPOSE_PROFILES=collector
COLLECTOR_LISTEN_IP=10.99.10.1
COLLECTOR_ALLOWED_CIDRS=192.168.10.0/24
```

Lalu jalankan `sudo bash /opt/nms/deploy.sh`.

- **`COLLECTOR_LISTEN_IP` diisi alamat server di VPN, bukan IP publik.** Syslog dan trap v2c tidak terenkripsi dan alamat
  pengirimnya bisa dipalsukan.
- Trap hanya diterima dari alamat perangkat yang terdaftar, dengan community atau user SNMPv3 yang sama seperti untuk
  polling. Perangkat baru dikenali paling lama 5 detik setelah ditambahkan.
- Syslog dari alamat yang diizinkan tetapi belum terdaftar tetap disimpan, tanpa nama perangkat.
- **Wajib diperiksa setelah dipasang:** `source_ip` harus alamat switch, bukan alamat router atau `172.x` milik Docker.
  Router VPN tidak boleh melakukan NAT untuk lalu lintas ini.

  ```sh
  sudo docker compose exec postgres psql -U nms -d nms -c "SELECT received_at, source_ip, device_id IS NOT NULL AS dikenal, left(message, 80) FROM device_logs ORDER BY received_at DESC LIMIT 10"
  ```

- Tiap perangkat dibatasi `COLLECTOR_MAX_LOGS_PER_DEVICE` log per detik (bawaan 200). Di atas itu sebagian dibuang dan
  satu alert `log_storm` muncul. Log disimpan `SYSLOG_RETENTION_DAYS` hari (bawaan 14) dan ikut dicadangkan.
- Jumlah yang diterima, ditolak, dan hilang ada di tabel `system_heartbeats`.
- Docker gagal membuka port bila alamat VPN belum ada saat server menyala. Jalankan `sudo docker compose up -d` setelah VPN aktif.

### Backup

Tiap hari pukul 02.30 ke `/opt/nms/backups`, disimpan 14 hari. Salin hasilnya ke luar server. Untuk mencadangkan sekarang:

```sh
sudo bash /opt/nms/deploy.sh backup
```

### Restore

Ini **mengganti seluruh isi database**. Pakai `.env` dengan `SNMP_CRYPTO_KEY` yang sama seperti saat backup dibuat.

```sh
sudo docker compose stop api worker collector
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
- **429 di halaman lain:** lebih dari 30 permintaan per detik dari satu alamat.
- **Container mulai ulang sendiri:** periksa `sudo docker inspect -f '{{.State.OOMKilled}}' NAMA`. Batasnya 256 MB per container
  dan 512 MB untuk PostgreSQL, diatur di `docker-compose.prod.yml`.

## 4. Checklist sebelum diandalkan

- [ ] Uji ke switch asli: polling, port putus dan tersambung, redaman, trap, dan syslog.
- [ ] Pesan uji masuk ke grup WhatsApp yang benar.
- [ ] `timedatectl` menunjukkan jam tersinkron, dan NTP aktif di switch.
- [ ] `source_ip` di log adalah alamat switch, bukan alamat Docker atau router.
- [ ] Dari internet hanya port 80, 443, dan SSH yang terbuka; 162 dan 514 hanya di alamat VPN.
- [ ] SNMP di switch hanya mengizinkan alamat server, read-only, dan memakai SNMPv3 bila didukung.
- [ ] Paket server terbaru, terutama Nginx yang menghadap internet: `sudo apt update && sudo apt upgrade`. Lakukan saat sepi,
      karena aplikasi lain di server ikut terpengaruh.
- [ ] Login SSH memakai kunci, bukan password.
- [ ] Salinan `/opt/nms/.env` dan backup database ada di luar server.
- [ ] Restore pernah dicoba dengan backup asli.
- [ ] Tiap orang punya akun sendiri dengan peran paling rendah yang cukup.

## 5. Uji menyeluruh

`deploy/smoke/run.sh` membangun semua image dan menguji stack lengkap dengan simulator, memakai proyek serta volume
sementara (`nms-smoke`) di port 18080 dan 18443. Data produksi tidak tersentuh. Yang diuji termasuk dua switch simulasi yang
putus sampai pesannya tiba di gateway WhatsApp tiruan, dan database yang mati di tengah jalan. Tambahkan `beban` untuk
mengukur pencarian log dan banjir syslog; jumlah log diatur `LOG_ROWS` (bawaan 200.000). Jangan dijalankan di server produksi: port-nya sama.
