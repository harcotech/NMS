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

- Pemasangan ada di `/opt/nms`. Tanpa `SNMP_CRYPTO_KEY` di `/opt/nms/.env`, kredensial SNMP di backup tidak bisa dibuka. Pasang
  **Penjaga** (bagian 3) supaya backup dan `.env` tersalin otomatis ke server lain dalam keadaan terenkripsi.
- Container hanya terbuka di `127.0.0.1:18080` dan `127.0.0.1:18443`. Nginx milik server melayani domainnya lewat
  `/etc/nginx/sites-enabled/zz-nms.conf`, jadi situs lain di server itu tetap berjalan. Program lain di port 80/443 tidak didukung.
- Bila konfigurasi Nginx ditolak, skrip mengembalikan yang lama. Skrip berhenti bila domainnya sudah diatur situs lain.
- **Server yang juga menjadi router, VPN, atau hypervisor:** Docker mengubah aturan firewall `FORWARD` dan bisa memutus
  lalu lintas yang diteruskan. Skrip meminta konfirmasi sebelum memasang Docker di server seperti itu.
- Sertifikat diperpanjang otomatis oleh certbot.
- Image NMS diunduh dari `ghcr.io/harcotech/nms` (lihat bagian 2). Bila tidak tersedia, server merakit sendiri: dibatasi pada
  RAM yang sedang kosong dikurangi 300 MB, dengan prioritas CPU rendah, supaya aplikasi lain di server tidak terganggu.
  Skrip berhenti sebelum merakit bila memori kosong kurang.

## 2. Perbarui

**Dari web:** menu **Pembaruan** (admin), lalu **Perbarui sekarang**. Bila gagal, sebab dan akhir log tampil di halaman itu.

**Perakitan di GitHub:** setiap push ke `main` dirakit GitHub Actions (`.github/workflows/images.yml`) menjadi satu paket,
`ghcr.io/harcotech/nms`, dengan tag `COMMIT-NAMA`. Server memeriksa tiap 5 menit dan baru menawarkan versi yang rakitannya sudah
selesai; **Periksa sekarang** mempercepatnya. Selama belum selesai, halaman Pembaruan menulis versi mana yang masih dirakit.

- Server mengunduh tanpa login, jadi paketnya harus publik. Paket ini langsung publik sejak rakitan pertama; bila dibuat ulang
  dan ternyata privat, ubah di **Packages** > **nms** > **Package settings** > **Change visibility**.
- Bila rakitan tidak ada setelah 60 menit (gagal, atau paketnya belum publik), versinya tetap ditawarkan dan server merakit
  sendiri, 30 menit atau lebih. Sebab kegagalannya ada di tab **Actions** di GitHub.
- Tiap Senin 02:00 WIB versi terbaru dirakit ulang dengan perbaikan keamanan image dasar. GitHub mematikan jadwal ini bila
  repo tidak aktif 60 hari; nyalakan lagi di tab **Actions**.

**Nomor versi** `vX.Y.Z` dihitung otomatis: `X.Y` dari `deploy/version`, dan `Z` naik satu di setiap commit. Untuk fitur besar,
naikkan isi `deploy/version`, misalnya `1.0` menjadi `1.1`; `Z` kembali ke 0. Commit sebelum berkas itu ada tampil sebagai kode
commit. Kode lengkapnya muncul saat nomor versi disorot. Fitur tiap versi tampil di **Riwayat versi** di halaman yang sama;
isinya ditulis di `frontend/src/lib/releases.ts`, di commit yang sama dengan fiturnya.

**Dari terminal**, dan sekali saja untuk mengaktifkan tombol di web pada pemasangan lama:

```sh
sudo bash /opt/nms/deploy.sh
```

Cara kerja tombol di web: container `api` hanya menaruh berkas kosong di `deploy/update/request`. Layanan systemd
`nms-request` di server yang menjalankan `deploy.sh`, dan `nms-check` memeriksa GitHub tiap 5 menit. API tidak mendapat akses
Docker atau root, dan tidak bisa memilih versi atau perintah. **Siapa pun yang bisa push ke branch `main` menentukan kode
yang dijalankan sebagai root di server**, jadi lindungi akun GitHub-nya dengan 2FA. Untuk mematikannya:

```sh
sudo systemctl disable --now nms-request.path nms-check.timer
```

Pembaruan berikutnya dari terminal mengaktifkannya lagi. Log layanan: `journalctl -u nms-request`.

Database dicadangkan dulu, lalu image versi itu diunduh dan migrasi diterapkan. PostgreSQL 17 ikut ditarik ke rilis perbaikan
terbaru, jadi jalankan ini minimal sebulan sekali walau tidak ada fitur baru. Halaman terputus sebentar saat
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

`METRICS_RETENTION_DAYS` (bawaan 30) juga berlaku untuk interface lama: sesi VPN atau PPP yang sudah digantikan sesi baru
dihapus setelah selama itu tidak terlihat. Port milik jalur dan port yang dipilih di Kontrol port tidak ikut dihapus.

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
- Interface yang dipantau lalu down bertingkat `critical`, jadi ikut terkirim dengan pengaturan bawaan. Matikan **Pantau** di
  halaman perangkat untuk interface yang tidak perlu dikabarkan, misalnya `<pppoe-...>` milik pelanggan.
- Gangguan dikirim saat itu juga. Pesan berikutnya ke grup yang sama berjarak minimal 3 detik, dan yang masuk selama jeda
  digabung.
- Bila gateway mati, pesan tetap di antrean dan diulang paling lama tiap menit, kira-kira selama sehari. Setelah itu
  berstatus `dead` dan bisa dikirim ulang lewat menu Notifikasi. Alert yang diakui sebelum masuk antrean tidak dikirim.
- Dashboard menampilkan peringatan bila sesi WhatsApp terputus atau ada pesan yang gagal. Penyebab lengkapnya ada di
  `GET /notifications/outbox` dan log worker.
- **Cadangan Telegram:** isi `TELEGRAM_BOT_TOKEN` dan `TELEGRAM_CHAT_ID`. Dipakai setelah WhatsApp gagal dua kali.
- WAHA adalah jalur tidak resmi, jadi nomornya bisa diblokir WhatsApp. Pakai nomor khusus, bukan nomor utama bisnis.
- Dengan `http://`, API key lewat tanpa enkripsi. Pakai `https://` bila WAHA berada di luar jaringan sendiri.

### Sirine

NMS bisa membunyikan sirine listrik biasa lewat relay WiFi [Shelly](https://shelly-api-docs.shelly.cloud), langsung ke
API lokalnya tanpa cloud. Relay mematikan sirine sendiri setelah waktunya habis, walau NMS atau VPN mati di tengah bunyi.

1. Pastikan tegangan dan arus sirine di bawah batas relay. Pemasangan ke listrik PLN dikerjakan teknisi listrik.
2. Sambungkan relay ke WiFi jaringan manajemen dan beri IP tetap. Jangan buka relay ke internet. NMS belum mendukung
   relay yang memakai password, jadi batasi aksesnya lewat jaringan.
3. Bila relay di balik VPN MikroTik, izinkan NMS menyalakannya. Ganti `192.168.10.50` dengan IP relay; aturan ini harus di
   atas aturan `drop` milik NMS:

   ```
   /ip firewall filter add chain=forward action=accept in-interface=wg-nms src-address=10.99.10.1 dst-address=192.168.10.50 protocol=tcp dst-port=80 comment="NMS sirine" place-before=[find chain=forward action=drop in-interface=wg-nms]
   ```

4. Di menu **Notifikasi**, tambah kanal **Sirine (relay Shelly)**, lalu tekan **Uji**. Sirine berbunyi sekitar 3 detik.

- Beberapa gangguan sekaligus dibunyikan sekali. Setelah berhenti, sirine diam minimal 60 detik.
- Sirine tidak berbunyi saat pulih, selama maintenance, di jam tenang, atau untuk gangguan yang sudah ada sebelum
  kanalnya disimpan. Yang dilewati tercatat di riwayat beserta alasannya.
- Bila relay tidak terjangkau, NMS mengulang sekitar 10 menit lalu menyerah. **Sirine tidak berbunyi bila internet kantor
  putus**, jadi jangan dipakai sebagai satu-satunya pemberitahuan.

### Alamat IP

Menu **Alamat IP** memetakan tiap jaringan: mana yang terpakai, kosong, dan belum dicatat. Jaringan di menu
**VPN / Site** sampai /24 sudah terisi saat versi ini dipasang; lainnya ditambah admin, dari /24 sampai /30.

- Perangkat di menu **Perangkat** terisi otomatis, termasuk router yang dipantau lewat alamat VPN-nya: NMS membaca semua
  alamat miliknya lewat SNMP.
- **Belum dicatat** (kuning) berasal dari tabel ARP perangkat yang dipantau, biasanya router yang menjadi gateway. Dibaca
  tiap 5 menit, dan hilang bila 7 hari tidak terlihat. Tidak ada perintah atau aturan firewall baru di router.
- **Kosong** berarti belum dicatat dan tidak terlihat aktif. Perangkat yang sedang mati juga tampak kosong, jadi catat
  perangkatnya sebelum memakai petanya untuk memilih IP.
- Jangan menulis password di catatan; operator bisa membacanya. Teknisi tidak melihat menu ini.

### Layanan (website, port, dan ping)

Menu **Layanan** memeriksa website, port TCP, dan ping dari server NMS, lalu mengirim `[DOWN]` dan `[UP]` ke grup yang
sama. Sertifikat HTTPS yang hampir habis juga dikabarkan.

- Yang bisa dicapai sama dengan jangkauan server: internet, dan jaringan di balik VPN. Config site buatan NMS hanya
  membuka SNMP dan ping di router, jadi pemeriksaan website atau port di balik VPN butuh aturan firewall tambahan di sana.
- Untuk aplikasi di server yang sama, pakai domainnya. `localhost` menunjuk ke container NMS sendiri, jadi ditolak.
- Jangan menaruh token di URL; alamatnya terlihat oleh semua pengguna NMS selain teknisi.
- Bila server NMS atau internetnya mati, tidak ada pesan yang terkirim. Pantau NMS dari tempat lain bila itu penting.
- `NMS tidak bisa mengirim ping`: sysctl `net.ipv4.ping_group_range` di container tidak mencakup uid 10001. Bawaan Docker
  sudah mengizinkannya.

### Cek upstream dari MikroTik (Netwatch)

Pemeriksaan di atas memakai internet server NMS. Untuk mengetahui apakah upstream **kantor** bermasalah, tujuannya harus
diperiksa oleh router: MikroTik mengeceknya dengan Netwatch, lalu NMS membaca hasilnya lewat SNMP tiap 10 detik.

1. RouterOS harus 7.25 ke atas, dan routernya sudah ada di menu **Perangkat** dengan status Up. Tidak perlu password atau
   aturan firewall baru.
2. Di NMS: menu **Layanan** > **Dari MikroTik**, pilih routernya. Tujuan siap pakai (TikTok, YouTube, Instagram, Facebook,
   WhatsApp, dan DNS) yang belum ada di router itu tampil di bawah daftarnya. Salin perintahnya ke terminal router. Contoh satu
   tujuan (bentuk perintahnya diuji di RouterOS 7.25.3):

   ```
   /tool netwatch add name="TikTok" host=[:resolve www.tiktok.com] type=tcp-conn port=443 interval=10s
   ```

3. Sekitar 15 detik kemudian tujuannya muncul di daftar. Centang, lalu **Pantau**.

- Perintah siap pakai memeriksa port 443, bukan ping. Di router yang internetnya putus lalu tersambung lagi, Netwatch jenis
  `icmp` bisa tetap down padahal ping manualnya lancar. Menyalakannya ulang setelah jeda memulihkannya:
  `/tool netwatch disable [find where type=icmp]; :delay 60s; /tool netwatch enable [find where type=icmp]`.
- Ping tetap berguna bila angka loss dibutuhkan dan internetnya jarang putus. Ganti akhir perintahnya menjadi
  `type=icmp interval=10s thr-avg=150ms thr-loss-percent=30`.
- `thr-avg` dan `thr-loss-percent` adalah batas kapan MikroTik menyatakan ping down. Bawaannya 100 ms dan 85%, jadi tanpa
  `thr-loss-percent` loss 50% masih dianggap up.
- Ping (`icmp`) mengirim 10 paket tiap kali, jadi kegagalannya langsung dikabarkan. Jenis lain hanya mencoba sekali, jadi NMS
  menunggu pemeriksaan berikutnya, paling lama sekitar 20 detik.
- Jenis `icmp` dan `tcp-conn` hanya menerima alamat IP. `[:resolve ...]` menyimpan alamat saat perintah dijalankan; bila
  tujuannya pindah alamat, isi ulang `host`-nya:
  `/tool netwatch set [find where name="TikTok"] host=[:resolve www.tiktok.com]`.
- Satu tujuan ping memakai sekitar 1 paket kecil per detik, kira-kira 260 MB per bulan bila internetnya berkuota; cek port lebih
  sedikit. Beban CPU-nya terlihat di baris `netwatch` dari `/tool profile duration=10s`. Hindari jenis `https-get`: ada
  laporan CPU naik terus setelah beberapa hari.
- Pesan `[DOWN]` menyebut nama router dan berapa tujuan yang down saat itu. Semua down berarti upstream; hanya sebagian
  berarti jalur ke tujuan itu.
- Selama router dalam mode maintenance, pesannya ditahan. Yang masih down setelah maintenance selesai baru dikabarkan.
- Beri setiap Netwatch nama yang berbeda. Mengganti namanya di MikroTik memutus pantauannya di NMS.
- Setelah router menyala, Netwatch baru bekerja 5 menit kemudian (`startup-delay`). Selama itu NMS tidak menganggapnya down.
- Bila upstream mati total dan router tidak terjangkau lewat jalur lain, yang muncul adalah perangkat down, bukan rincian per
  tujuan.
- Upstream lebih dari satu: buat Netwatch per upstream dan arahkan masing-masing dengan rute atau `src-address` di MikroTik.

### Jalur antar-switch dan redaman SFP

- Laporan port putus dari `collector` langsung diperiksa ulang ke kedua switch. Tanpa collector, perubahan baru diketahui
  pada polling berikutnya.
- Alert jalur berada di tingkat `critical`, jadi ikut terkirim ke WhatsApp.
- SFP dibaca tiap 5 menit. Batas redaman kosong sampai diatur. Setelah sekitar 1 jam, menu Redaman, tombol **Isi batas otomatis**,
  mengisinya dari RX normal tiap port; pastikan jalurnya sedang normal. Untuk satu port: tombol **Atur batas**.
  Pakai angka sensitivitas dari datasheet SFP.
- Di Zyxel MGS3520, RX -32,0 dBm adalah nilai terendah: tidak ada cahaya, atau modul SFP-nya tidak bisa mengukur. Bila
  portnya tetap tersambung, abaikan angka itu dan jangan isi batas redamannya.

### Disable dan Enable port dari NMS

Baru untuk MikroTik di balik VPN. Tombolnya untuk admin dan operator; teknisi hanya melihat statusnya. NMS masuk ke perangkat
lewat SSH, dan router site hanya meneruskannya.

Halaman perangkat, **Kontrol port**:

1. Tempel perintah pertama di MikroTik site. Cukup sekali per site: hanya NMS yang boleh SSH (TCP 22) ke jaringan site itu.
2. Tempel perintah kedua di perangkat yang portnya akan dikendalikan. MikroTik lalu meminta password; ketik password baru.
   User-nya hanya bisa dipakai dari alamat NMS, dan tidak bisa reboot atau mengubah user.
3. Isi username dan password yang sama di NMS, lalu **Simpan dan uji**.
4. Centang port yang boleh dimatikan, lalu simpan. Coba dulu dengan port yang tidak dipakai.

- **Jangan centang port yang menjadi jalan NMS ke perangkat itu.** Bila dimatikan, Enable dari NMS tidak sampai.
- Port menyala lagi sendiri setelah 60 menit. Jadwalnya dipasang di MikroTik sebelum portnya dimatikan, jadi tetap jalan walau
  NMS mati atau MikroTik-nya dinyalakan ulang.
- Notifikasi jalur ditahan selama port mati, dan grup dikabari [PORT DIMATIKAN] lalu [PORT DINYALAKAN].
- **Mematikan port belum tentu memadamkan laser SFP.** Sebelum menyambung alat ukur, pastikan dengan power meter.
- NMS mengingat kunci SSH perangkat sejak login pertama. Bila perangkatnya diganti atau di-reset, NMS menolak masuk sampai
  login-nya disimpan ulang.
- Diuji di RouterOS 7.25.3. RouterOS menolak login sementara bila ada sekitar sepuluh login beruntun; tunggu 10 detik.

### CPU, RAM, dan suhu perangkat

- Dibaca di setiap polling lewat SNMP yang sama, tanpa pengaturan tambahan di perangkat. MikroTik, Cisco, dan Zyxel MGS3520
  memakai tabelnya sendiri; perangkat lain memakai HOST-RESOURCES-MIB dan ENTITY-SENSOR-MIB (suhunya dibaca tiap 5 menit).
  Zyxel MGS3520 tidak melaporkan suhu perangkatnya.
- Bagian yang tidak dilaporkan perangkat tidak tampil. Router virtual (CHR) dan sebagian RouterBOARD kecil tidak punya sensor
  suhu.
- Batas bawaan: CPU dan RAM 90%, suhu 80 °C, semuanya kritis. Ubah atau kosongkan per perangkat di halaman perangkat, tombol
  **Atur batas**.
- CPU dinilai dari rata-rata 5 menit supaya lonjakan sesaat tidak dikabarkan. Alert selesai setelah nilainya di bawah 90% dari
  batasnya.
- Suhu yang dipakai adalah sensor terpanas di luar modul SFP.
- Perangkat yang tidak menjawab tabel ini dicoba lagi 5 menit kemudian; status dan trafiknya tetap dibaca di setiap polling.

### Paket rusak dan paket dibuang

- **Error** adalah paket yang rusak; sebabnya biasanya kabel, konektor, atau SFP. **Discard** adalah paket utuh yang dibuang
  perangkat; sebabnya biasanya port penuh (arah keluar) atau VLAN yang tidak terdaftar di port itu (arah masuk).
- Keduanya dinilai terpisah per arah, dalam persen dari paket di port itu. Batas bawaannya 0,01% untuk error dan 1% untuk
  discard, dan jumlahnya sedikitnya 60 per menit. Tingkatnya peringatan.
- Perangkat yang tidak menghitung paketnya dinilai dari jumlah per menit saja.
- Interface VLAN seperti `VLAN-IF28` atau `Vlan28` tidak dinilai, karena hitungannya mengulang port fisiknya.

### OLT dan ONU

OLT ditambahkan di menu Perangkat seperti switch, memakai SNMP. Belum pernah diuji ke OLT sungguhan; susunan datanya
mengikuti rekaman dan catatan dari perangkat lain.

- **Port PON dan uplink** dipantau seperti port switch: status, trafik, dan alert saat putus.
- **ONU** tidak dianggap port. Jumlah yang online dan daftar yang offline tampil per PON di halaman perangkat dan dashboard
  teknisi. Satu ONU yang putus tidak dikabarkan.
- **Alert ke grup** terkirim bila 5 ONU atau lebih di satu PON putus dalam 3 menit, atau semua ONU di PON itu (sedikitnya 2).
  Selesai setelah sebagian besar kembali. Bila port PON-nya sendiri putus, hanya alert port yang dikirim.
- Setelah OLT menyala ulang, ONU diberi 10 menit untuk mendaftar lagi sebelum dianggap putus.

| Merek | Yang terbaca |
|---|---|
| Vsol EPON | ONU dikenali dari nama interface, mis. `EPON0/1:3` |
| Hioso EPON | ONU dari tabel Hioso (HA7302). HA7304 dilaporkan tidak menyediakannya, jadi hanya port PON dan uplink. Community paling panjang 15 karakter |
| Tenda TES7001 | Dilaporkan tidak punya SNMP. Pakai cek ping di menu Layanan, dan pantau port router atau switch yang tersambung ke OLT |

### VPN ke jaringan switch

Dipakai bila switch hanya punya IP lokal. Router di tiap site menghubungi server, jadi site tidak butuh IP publik.

1. Matikan dulu WireGuard lain di server yang memakai UDP 51820, atau isi `VPN_PORT` di `/opt/nms/.env`.
2. Aktifkan. Perintah ini juga menyalakan penerima trap dan syslog:

   ```sh
   sudo bash /opt/nms/deploy.sh vpn
   ```

3. Buka UDP 51820 di firewall penyedia VPS dan `ufw` bila aktif.
4. Di web, menu **VPN / Site**: isi **Alamat publik**, tambah site beserta jaringan switchnya, lalu salin **Config**.
   Domain harus mengarah langsung ke server, tanpa proxy seperti Cloudflare.
5. Pasang config di router. Untuk MikroTik (RouterOS 7), tempel di terminal, lalu geser semua aturan berkomentar `NMS` ke
   atas aturan firewall dan NAT lain dengan urutan yang sama. Untuk Linux, simpan sebagai `/etc/wireguard/wg-nms.conf`
   dengan izin 600, lalu `systemctl enable --now wg-quick@wg-nms`.
6. Di switch, arahkan trap ke `10.99.10.1` port 162 dan syslog ke `10.99.10.1` port 514, lalu izinkan SNMP dari
   `10.99.10.1`. Gateway switch harus router site itu; bila bukan, tambahkan rute ke `10.99.10.0/24`.

- **Config berisi kunci.** Jangan dikirim lewat chat. Salinan kunci site di NMS dihapus setelah site tersambung.
- **Site hanya bisa mengirim trap, syslog, dan ping ke NMS.** Site tidak bisa mencapai database, internet server, atau
  site lain. NMS tidak melakukan NAT, jadi alamat asli switch tetap terlihat.
- **Rentang yang tidak bisa dipakai site:** `10.99.10.0/24` dan jaringan Docker milik NMS. Alamat Docker NMS terlihat dengan
  `sudo docker compose exec vpn-gateway ip -4 addr`.
- Hanya container `vpn-gateway` yang punya hak `NET_ADMIN`, dan hanya atas jaringannya sendiri. Worker dan collector
  menumpang jaringan itu, sehingga ikut dimulai ulang sekitar 15 detik setelah gateway mulai ulang.
- **Mematikan VPN:** hapus `:deploy/vpn.yml` dari `COMPOSE_FILE` dan `vpn` dari `COMPOSE_PROFILES` di `.env`, isi
  `COLLECTOR_ALLOWED_CIDRS` atau hapus juga `collector`, lalu jalankan `sudo bash /opt/nms/deploy.sh`.

### Trap dan syslog dari switch

Dengan VPN di atas, bagian `.env` ini tidak diperlukan. Tanpa VPN bawaan:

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
- Ukuran semua log dibatasi `SYSLOG_MAX_MB` (bawaan 4000). Bila terlampaui, hari tertua dibuang lebih awal. Bila log hari ini
  saja sudah melebihinya, hanya error dan event port yang disimpan sampai hari berganti (UTC), dan dashboard menulis
  **Penerima syslog: dibatasi**.
- Jumlah yang diterima, ditolak, dan hilang ada di tabel `system_heartbeats`.
- Docker gagal membuka port bila alamat VPN belum ada saat server menyala. Jalankan `sudo docker compose up -d` setelah VPN aktif.

### Backup

Tiap hari pukul 02.30 ke `/opt/nms/backups`, disimpan 14 hari atau sampai totalnya 3 GB; tiga terbaru selalu ada. Bila gagal
atau tidak berjalan lebih dari 26 jam, alert `backup` dikirim ke grup. Backup ini hilang bersama servernya, jadi pasang juga
**Penjaga** di bawah. Untuk mencadangkan sekarang:

```sh
sudo bash /opt/nms/deploy.sh backup
```

### Penjaga dan backup di server lain

`deploy/watchdog.sh` dipasang di server **lain** yang selalu menyala, misalnya VPS WAHA. Skrip itu:

- memeriksa NMS tiap menit. Bila NMS bermasalah lebih dari 2 menit, dan saat pulih, grup WhatsApp dikabari langsung lewat WAHA
  tanpa melalui NMS. Berlaku untuk server mati, database mati, sertifikat habis, dan worker yang berhenti;
- mengambil backup terbaru dari server NMS tiap jam, dan menyimpannya 14 hari atau sampai 5 GB. Bila 30 jam tidak ada yang baru,
  grup dikabari.

Isi paketnya database dan `.env`, dienkripsi di server NMS dengan **kata sandi pemulihan** buatan Anda. Server penjaga tidak bisa
membukanya. Kunci SSH-nya hanya bisa mengambil paket itu, tidak bisa menjalankan perintah lain.

**Pasang.** Perbarui dulu NMS ke `v1.8.0` ke atas. Lalu di server penjaga:

```sh
curl -fsSLO https://raw.githubusercontent.com/harcotech/NMS/main/deploy/watchdog.sh
sudo bash watchdog.sh
```

Jawab pertanyaannya. Skrip lalu menampilkan satu perintah `deploy.sh offsite ...` untuk dijalankan di server NMS; di sanalah kata
sandi pemulihan dibuat. Setelah itu kembali ke server penjaga dan tekan Enter.

- **Simpan kata sandi pemulihan di luar kedua server.** Tanpa itu, semua salinannya tidak berguna. Selama server NMS masih hidup,
  kata sandinya bisa dilihat dengan `sudo cat /etc/nms-offsite.key`. Untuk menggantinya, hapus berkas itu lalu jalankan lagi
  perintah `offsite`; paket lama tetap memakai kata sandi lama.
- Keadaannya: `sudo bash /usr/local/lib/nms-watchdog/watchdog.sh status`. Masalahnya: `journalctl -u nms-watchdog -u nms-watchdog-pull`.
- Perbarui skrip atau ubah pengaturan dengan mengulang kedua perintah di atas.
- **"Permission denied"** walau perintah `offsite` sudah dijalankan: `AllowUsers` atau `AllowGroups` di `/etc/ssh/sshd_config` server
  NMS belum memuat `nms-backup`.
- Bila kedua server ada di penyedia yang sama, simpan sesekali satu paket di tempat ketiga, misalnya komputer kantor.
- **Copot:** `sudo systemctl disable --now nms-watchdog.timer nms-watchdog-pull.timer`. Backup-nya tetap ada di
  `/var/lib/nms-watchdog/backups`.

### Disk

Disk yang penuh menghentikan semua aplikasi di server, bukan hanya NMS. Karena itu:

- Tiap pembaruan menghapus image NMS versi lama dan memangkas cache build NMS ke 6 GB. Image, cache, dan volume aplikasi lain
  tidak disentuh.
- Bila ruang kosong kurang dari 8 GB saat memperbarui, seluruh cache build NMS dihapus dulu. Build itu jadi lebih lama.
- Worker membaca sisa disk tiap 30 detik. Di bawah 25% atau 15 GB, mana yang lebih kecil, dashboard menulis **mulai penuh**. Di
  bawah 15% atau 8 GB, alert `disk_space` dikirim ke grup.

Untuk melihat pemakaian Docker: `sudo docker system df`. Jangan memakai `docker system prune`, karena itu juga menghapus milik
aplikasi lain.

### Restore

**Server NMS rusak atau hilang.** Siapkan server Ubuntu baru, arahkan DNS domainnya ke sana, lalu ambil paket terbaru dari server
penjaga dan pulihkan. Yang diminta hanya kata sandi pemulihan:

```sh
scp root@ALAMAT-SERVER-PENJAGA:/var/lib/nms-watchdog/backups/nms-TANGGAL.gpg .
curl -fsSLO https://raw.githubusercontent.com/harcotech/NMS/main/deploy.sh
sudo bash deploy.sh restore nms-TANGGAL.gpg
```

- Akun, perangkat, layanan, kanal notifikasi, dan riwayat kembali seperti saat backup dibuat. Data setelahnya hilang.
- Bila DNS belum mengarah ke server baru, NMS sudah terisi tetapi langkah sertifikat gagal. Setelah DNS benar, jalankan
  `sudo bash /opt/nms/deploy.sh`.
- Router yang memakai VPN ke NMS tersambung lagi sendiri bila endpoint-nya nama domain. Bila berupa alamat IP, ubah di menu
  **VPN / Site** dan di router.
- Jalankan lagi `watchdog.sh` di server penjaga, karena kunci SSH server NMS berubah.

Perintah yang sama di server yang masih berisi NMS **mengganti seluruh isi database**, setelah meminta konfirmasi dan mencadangkan
isi yang sekarang.

**Dari `/opt/nms/backups` di server yang sama.** Ini juga mengganti seluruh isi database. Pakai `.env` dengan `SNMP_CRYPTO_KEY` yang
sama seperti saat backup dibuat.

```sh
sudo docker compose --profile "*" stop api worker collector vpn-gateway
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
- [ ] Bila memakai sirine: tombol **Uji** membunyikannya, lalu sirine berhenti sendiri.
- [ ] Bila memakai Kontrol port: satu port percobaan mati dan menyala lagi dari NMS, dan power meter membuktikan lasernya padam.
- [ ] `timedatectl` menunjukkan jam tersinkron, dan NTP aktif di switch.
- [ ] `source_ip` di log adalah alamat switch, bukan alamat Docker atau router.
- [ ] Dari internet hanya port 80, 443, SSH, dan UDP VPN yang terbuka; 162 dan 514 hanya di alamat VPN.
- [ ] Setelah server di-restart, `sudo docker compose ps` menunjukkan semua container `healthy` dan site VPN terhubung lagi.
- [ ] SNMP di switch hanya mengizinkan alamat server, read-only, dan memakai SNMPv3 bila didukung.
- [ ] Paket server terbaru, terutama Nginx yang menghadap internet: `sudo apt update && sudo apt upgrade`. Lakukan saat sepi,
      karena aplikasi lain di server ikut terpengaruh.
- [ ] Login SSH memakai kunci, bukan password.
- [ ] Penjaga berjalan di server lain, dan statusnya menunjukkan backup terbaru.
- [ ] Kata sandi pemulihan tersimpan di luar kedua server.
- [ ] Restore pernah dicoba dengan backup asli.
- [ ] Tiap orang punya akun sendiri dengan peran paling rendah yang cukup.

## 5. Uji menyeluruh

`deploy/smoke/run.sh` membangun semua image dan menguji stack lengkap dengan simulator, memakai proyek serta volume
sementara (`nms-smoke`) di port 18080 dan 18443. Data produksi tidak tersentuh. Yang diuji termasuk dua switch simulasi yang
putus sampai pesannya tiba di gateway WhatsApp tiruan dan relay sirine tiruan menyala, layanan yang mati lalu hidup, dan database yang mati di tengah jalan. Tambahkan `beban` untuk
mengukur pencarian log dan banjir syslog; jumlah log diatur `LOG_ROWS` (bawaan 200.000). Jangan dijalankan di server produksi: port-nya sama.
