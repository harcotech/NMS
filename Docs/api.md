# Kontrak API dan WebSocket

Semua path diawali `/api/v1`. Isi permintaan dan jawaban berupa JSON, waktu memakai RFC 3339 (UTC), dan isi
permintaan dibatasi 64 KiB. Tipe lengkap tiap objek ada di `frontend/src/lib/api.ts`.

## Autentikasi

- `Authorization: Bearer <access_token>`, berlaku 15 menit.
- Refresh token hanya ada di cookie `HttpOnly` dan diganti setiap kali dipakai. Token yang dipakai dua kali menutup
  semua sesi user itu, jadi klien tidak boleh menukar token yang sama secara bersamaan.
- Role: `technician` (hanya dashboard teknisi), `viewer` (melihat), `operator` (mengelola pemantauan dan alert), `admin` (semua).
- `technician` hanya diterima di `GET /auth/me`, `POST /auth/ws-ticket`, `GET /dashboard/summary`, `GET /dashboard/devices`,
  `GET /links`, `GET /alerts`, `GET /optics`, `GET /pons`, dan `GET /devices/{id}/interfaces`. Selain itu 403, walau tertulis "semua" di bawah.

| Endpoint | Role | Keterangan |
| --- | --- | --- |
| `GET /health` | publik | `{status, database, worker?}`; 503 bila database mati. `worker: "down"` tetap 200: web hidup, tetapi pemantauannya berhenti |
| `POST /auth/login` | publik | `{username, password}` menjadi `Session` |
| `POST /auth/refresh` | cookie | `Session` baru |
| `POST /auth/logout` | cookie | menutup sesi ini |
| `GET /auth/me` | semua | user yang sedang login |
| `POST /auth/ws-ticket` | semua | `{ticket, expires_in}` |
| `GET, POST /users` | admin | daftar, buat |
| `PATCH, DELETE /users/{id}` | admin | ubah, hapus |
| `GET /devices` | semua | `search`, `status`, `pop_id`, `limit`, `offset` |
| `POST /devices` | admin | `DeviceInput` |
| `GET /devices/{id}` | semua | kredensial SNMP hanya berupa ringkasan |
| `PATCH /devices/{id}` | operator | `hostname_or_ip`, `snmp_port`, dan `snmp` khusus admin |
| `DELETE /devices/{id}` | admin | riwayat metrik dan alert ikut terhapus |
| `POST /devices/{id}/test-snmp` | operator | selalu 200; hasilnya di `success` dan `error` |
| `PATCH /devices/{id}/health` | operator | batas alert: `{cpu_limit?, memory_limit?, temperature_limit?}`, `null` mematikan |
| `POST /devices/{id}/maintenance` | operator | `{duration_minutes}`, 1 sampai 10080 |
| `DELETE /devices/{id}/maintenance` | operator | mengakhiri maintenance |
| `GET, DELETE /devices/{id}/port-control` | admin | login SSH (tanpa password), perintah persiapan, dan port yang boleh dimatikan; `DELETE` ditolak 409 selama ada port yang masih mati. Lihat Kontrol port |
| `PUT /devices/{id}/port-control/login` | admin | `{username, password}`; disimpan, lalu langsung dicoba lewat worker |
| `POST /devices/{id}/port-control/login/test` | admin | uji login yang tersimpan |
| `PUT /devices/{id}/port-control/ports` | admin | `{interface_ids}`, maksimal 64; 409 bila login belum pernah berhasil |
| `GET /pops` | semua | `search`, `limit`, `offset` |
| `POST /pops` | admin | `{name, code?, location?, notes?}` |
| `GET /pops/{id}` | semua | |
| `PATCH, DELETE /pops/{id}` | admin | hapus ditolak (409) bila masih ada perangkat |
| `GET /ip-networks` | operator | semua jaringan yang didokumentasikan. Lihat Alamat IP |
| `POST /ip-networks` | admin | `{cidr, name, notes?}`, /24 sampai /30; 409 bila bertumpang tindih |
| `PATCH, DELETE /ip-networks/{id}` | admin | `{name?, notes?}`; hapus ditolak (409) bila masih ada catatan |
| `GET /ip-networks/{id}/addresses` | operator | alamat yang terpakai saja |
| `POST /ip-addresses` | admin | `{address, name, kind?, pop_id?, notes?}`; perangkat yang dipantau hanya `{address, notes}` |
| `PATCH, DELETE /ip-addresses/{id}` | admin | alamatnya sendiri tidak bisa diganti |
| `GET /links` | semua | `status`, `device_id`, `pop_id`, `limit`, `offset` |
| `POST /links` | admin | `{name, a_interface_id, b_interface_id, notify_mode?, enabled?}` |
| `GET /links/{id}` | semua | |
| `PATCH, DELETE /links/{id}` | admin | mengganti port mengembalikan status ke `unknown`. `down_since` adalah awal gangguan dan baru kosong saat kedua sisi pulih |
| `POST, DELETE /links/{id}/maintenance` | operator | sama seperti maintenance perangkat |
| `GET /links/{id}/events` | semua | riwayat status jalur, terbaru dulu; `limit`, `cursor` |
| `GET /devices/{id}/interfaces` | semua | `limit`, `offset`, `include_inactive`; baris `notPresent` yang sudah digantikan interface bernama sama, atau sesi MikroTik penggantinya (`<l2tp-NAMA-1>`), tidak disertakan dan jumlahnya ada di `hidden`, kecuali port milik jalur; baris seperti itu dihapus worker setelah `METRICS_RETENTION_DAYS`; memuat sampel terakhir, `is_sfp`, serta redaman dan suhu modul (`temperature_c`) di `optics` |
| `GET /devices/{id}/metrics` | semua | ketersediaan, waktu respons, CPU, RAM, dan suhu |
| `PATCH /interfaces/{id}` | operator | `{is_monitored}` |
| `GET /interfaces/{id}/metrics` | semua | trafik, error, discard |
| `GET /interfaces/{id}/optics` | semua | keadaan SFP terakhir di `snapshot`, dan tren redaman |
| `PATCH /interfaces/{id}/optics` | operator | `{rx_warn_low_dbm?, rx_crit_low_dbm?}` dalam dBm, `null` mematikan; 409 bila port belum pernah melaporkan SFP |
| `POST /interfaces/{id}/disable`, `.../enable` | operator | matikan port, atau nyalakan lagi; 200 dengan hasilnya di `success` dan `message` |
| `GET /pons` | semua | ONU per port PON di OLT aktif, yang paling banyak offline lebih dulu: `online`, `total`, dan daftar `offline` (`number`, `since`; `null` bila sudah offline sejak pertama dipantau); `device_id`. Saat `device_status` bukan `up`, isinya keadaan terakhir yang terbaca. ONU tidak muncul di `/devices/{id}/interfaces` |
| `GET /optics/normals` | operator | RX normal tiap port dan batas yang diusulkan darinya; `interface_id` untuk satu port |
| `GET /optics` | semua | semua port ber-SFP yang dipantau di perangkat aktif, yang bermasalah lebih dulu; `status`, `pop_id`, `search`, `include_inactive`, `limit`, `offset`; port yang tidak tersambung tidak disertakan dan jumlahnya ada di `hidden`, kecuali port milik jalur |
| `GET /logs` | semua | log semua perangkat, lihat Log |
| `GET /dashboard/summary` | semua | lihat Ringkasan dashboard |
| `GET /dashboard/devices` | semua | perangkat aktif: nama, POP, status, dan `health`, tanpa alamat atau SNMP |
| `GET /dashboard/traffic` | semua | jumlah trafik semua interface yang dipantau, lihat Metrik |
| `GET /dashboard/link-history` | semua | perubahan status semua jalur aktif; `minutes` 1 sampai 10080, bawaannya 1440 (24 jam) |
| `GET /dashboard/services` | semua kecuali teknisi | riwayat semua layanan aktif dalam satu jawaban, lihat Ringkasan dashboard |
| `GET /reports/availability` | semua | `from`, `to`; ketersediaan dan jumlah gangguan tiap perangkat |
| `GET /services` | semua kecuali teknisi | layanan yang dipantau, yang down lebih dulu; `search`, `limit`, `offset`. Lihat Layanan |
| `POST /services` | admin | `{name, kind, target, port?, keyword?, expected_status?, ignore_tls?, interval_sec?, timeout_sec?, retries?, enabled?}` |
| `GET /netwatch` | admin | MikroTik yang dipantau beserta Netwatch-nya: `[{id, name, probes: [{key, kind, host, status, ambiguous, service_id}]}]` |
| `POST /services/netwatch` | admin | `{device_id, keys}`, 1–100 pilihan; `{ids}`. 409 bila sudah dipantau |
| `GET /services/{id}` | semua kecuali teknisi | |
| `PATCH, DELETE /services/{id}` | admin | `kind` tidak bisa diubah. `enabled: false` menjeda dan menutup alert-nya; menghapus ikut menghapus riwayatnya |
| `GET /services/{id}/checks` | semua kecuali teknisi | `from`, `to`, `bucket`; `latency_ms`, `latency_ms_max`, `loss_percent`, `loss_percent_max`, `uptime_percent`, dan `failures` per bucket |
| `GET /alerts` | semua | `status`, `severity`, `device_id`, `service_id`, `limit`, `offset`. Tiap alert milik satu perangkat (`device_id`) atau satu layanan (`service_id`); yang lain `null`. Keduanya `null` untuk alert server NMS sendiri: `disk_space` dan `backup` |
| `POST /alerts/{id}/acknowledge` | operator | |
| `POST /alerts/{id}/resolve` | operator | |
| `GET /notifications/channels` | operator | keadaan gateway di `healthy` dan `health_detail` |
| `POST /notifications/channels` | admin | `{name, provider, target, base_url?, session?, secret?, min_severity?, is_fallback?, siren?, enabled?}` |
| `PATCH, DELETE /notifications/channels/{id}` | admin | kanal dari `.env` ditolak (409) |
| `POST /notifications/test` | admin | `{channel_id}`; 202, hasilnya di riwayat |
| `GET /system/update` | admin | commit dan nomor versi (`current_version`, `latest_version`) yang terpasang dan terbaru, `building` (versi yang masih dirakit GitHub), `commits` yang belum terpasang, dan `run` terakhir (`running`, `success`, `failed`) |
| `POST /system/update` | admin | tanpa isi; `202`, atau `409` bila sudah diminta, sedang berjalan, atau belum aktif di server |
| `POST /system/update/check` | admin | minta server memeriksa GitHub sekarang; `202` |
| `GET /vpn/server` | admin | public key, alamat publik, dan keadaan gateway; kunci privat tidak pernah dikembalikan |
| `PATCH /vpn/server` | admin | `{endpoint_host}` |
| `GET /vpn/peers` | admin | semua site beserta handshake dan RX/TX |
| `POST /vpn/peers` | admin | `{name, allowed_subnets, public_key?, enabled?}`; lihat VPN |
| `PATCH, DELETE /vpn/peers/{id}` | admin | `name`, `allowed_subnets`, `enabled`, `public_key`, `regenerate_keys` |
| `GET /vpn/peers/{id}/config` | admin | `format=wg` atau `mikrotik`; **berisi kunci**, `no-store`, dan setiap pengambilan dicatat |
| `GET /notifications/outbox` | operator | `status`, `channel_id`, `limit`, `offset` |
| `POST /notifications/outbox/{id}/retry` | operator | hanya untuk `failed` dan `dead` |

Daftar menjawab `{items, total}`, kecuali yang memakai `cursor`: `{items, next_cursor}` tanpa jumlah total. Kirim
`next_cursor` apa adanya untuk halaman berikutnya; `null` berarti sudah habis. `status=active` pada alert berarti
`open` atau `acknowledged`.

## Ringkasan dashboard

- `devices`, `services`, `links`, `active_alerts`, `traffic`, `top_interfaces`, dan `notifications`.
- `timezone`: `APP_TIMEZONE`, dipakai web untuk semua jam.
- `pops`: `{total, items}`, yang bermasalah lebih dulu, paling banyak 100. `status`: `down` (semua perangkat mati),
  `degraded` (sebagian mati, atau ada jalur yang `down` atau `degraded`), `up`, atau `unknown`.
- `optical_warnings`: `{critical, warning}`, jumlah alert redaman yang masih aktif.
- `system`: bagian NMS sendiri. `worker` selalu ada; `trap_receiver` dan `syslog_collector` muncul setelah collector pernah
  berjalan. `down` bila tidak memberi tanda selama satu menit. Worker yang mati tidak mengirim event, jadi klien perlu
  memuat ulang ringkasan secara berkala.
  - `syslog_collector` membawa `logs_full`: `true` berarti ukuran log mencapai `SYSLOG_MAX_MB`, jadi hanya error dan event port
    yang disimpan.
  - `disk` membawa `free_bytes` dan `total_bytes`. `degraded`: sisa di bawah 25% atau 15 GB, mana yang lebih kecil; `down`: di
    bawah 15% atau 8 GB.
  - `backup` muncul setelah backup harian pernah berjalan. `last_heartbeat_at` adalah backup terakhir yang berhasil, `null` bila
    belum pernah. `down` bila yang terakhir gagal atau sudah lewat 26 jam.

`GET /dashboard/link-history` menjawab `{from, to, links: [{id, name, changes: [{at, status}]}]}`, urut waktu. Tiap status
berlaku sampai perubahan berikutnya. Yang pertama bisa terjadi sebelum `from`; bila sesudahnya, keadaan sebelum itu tidak
diketahui. Paling banyak 500 perubahan terbaru per jalur.

`GET /dashboard/services` memakai `from`, `to`, dan `bucket` seperti Metrik, dan menjawab `{from, to, bucket, total,
services}`: layanan yang tidak dijeda, yang down lebih dulu, paling banyak 20 dari `total`. Tiap layanan membawa `id`, `name`,
`status`, `status_since`, `last_latency_ms`, `last_error`, `interval_sec` (untuk Netwatch: interval polling router),
`timed` (`false` bila jenisnya tidak mengukur waktu respons), dan `points: [{at, latency_ms, checks, failures}]`. Bucket tanpa
pemeriksaan tidak dikirim.

## Log

- Bawaannya 24 jam terakhir. `from` dan `to` paling jauh 92 hari; `limit` 1 sampai 200.
- `device_id`, `pop_id`, dan `severity` (0 sampai 7: tingkat itu dan yang lebih gawat).
- `q` mencari potongan teks di isi pesan, minimal 3 karakter, tanpa membedakan huruf besar.
- Saat pindah halaman, kirim juga `from` dan `to` dari jawaban pertama.
- Pencarian yang melewati 5 detik dihentikan dan dijawab 422 di field `from`.
- `severity` berasal dari prioritas syslog. Format bawaan MikroTik tidak punya prioritas, jadi tingkatnya dibaca dari topik di awal
  pesan: `critical` 2, `error` 3, `warning` 4, `info` 6, `debug` 7. `null` bila keduanya tidak ada.
- `event`: `link_down` atau `link_up` bila log itu mengabarkan port.
- `device_id` bernilai `null` bila pengirimnya belum terdaftar. `received_at` waktu NMS; `source_timestamp` jam perangkat.

## CPU, RAM, dan suhu

- `health` di jawaban perangkat berisi `cpu_percent`, `memory_percent`, `temperature_c` (sensor terpanas di luar modul SFP),
  dan batas alert-nya: `cpu_limit`, `memory_limit`, `temperature_limit`.
- `reports_load` dan `reports_temperature`: perangkat pernah melaporkan CPU atau RAM, dan suhu.
- Nilai `null` berarti tidak dilaporkan, perangkat tidak Up, atau pembacaan terakhirnya sudah lewat 15 menit (atau 3 kali
  interval polling, mana yang lebih lama).
- Batas CPU dan RAM 1 sampai 100 persen, suhu 20 sampai 125 °C. Batas `null` berarti tidak diperiksa.
- Alert CPU memakai rata-rata 5 menit (paling sedikit 2 kali interval polling); RAM dan suhu langsung. Alert selesai setelah
  nilainya di bawah 90% dari batas. Batas baru berlaku di polling berikutnya.

## Redaman SFP

- `snapshot` bernilai `null` bila port belum pernah melaporkan SFP. Nilai `null` di dalamnya berarti tidak dilaporkan.
- `status`: `ok`, `warning`, `critical`, atau `unknown` (RX tidak dilaporkan, atau batasnya belum diisi).
- Batas kritis tidak boleh lebih tinggi dari batas peringatan. Alert memakai batas baru saat redaman dibaca berikutnya.
- Tren memakai parameter yang sama seperti Metrik. `rx_power_dbm_min` adalah redaman terburuk dalam bucket itu.
- `GET /optics/normals` tidak mengubah apa pun. `normal_dbm` adalah median RX 7 hari terakhir, tanpa pembacaan -40 dBm (tidak
  ada cahaya). `suggestion` berisi peringatan 3 dB dan kritis 6 dB di bawahnya; kritisnya tidak pernah di bawah kemampuan terima
  SFP biasa (1G: -19, atau -17 untuk 850 nm; 10G: -14, atau -9,5). Bila `null`, sebabnya di `unsuggested`: `few_readings`
  (kurang dari 12 pembacaan) atau `near_minimum` (peringatannya sendiri sudah di bawah kemampuan itu).

## Alamat IP

`GET /ip-networks/{id}/addresses` mengembalikan alamat yang terpakai, berurutan; yang tidak tercantum berarti kosong:

```json
[{"address": "192.0.2.10", "state": "recorded", "record_id": "...", "device_id": null, "device_enabled": null,
  "name": "CCTV gudang", "kind": "CCTV", "pop_id": null, "pop_name": null, "notes": null,
  "mac": "02:00:00:00:00:10", "seen_at": "2027-01-02T03:00:00Z"}]
```

- `monitored`: milik perangkat di menu Perangkat, baik alamat yang dipakai NMS maupun alamat lain yang dilaporkan
  perangkatnya lewat SNMP (`ipAddrTable`). Nama, jenis, dan POP mengikuti perangkatnya; `notes` dari catatan.
- `recorded`: catatan pengguna. `unrecorded`: belum ada catatannya, tetapi terlihat di tabel ARP perangkat yang
  dipantau.
- `mac` dan `seen_at` berasal dari tabel ARP (`ipNetToMediaTable`), dibaca tiap 5 menit dan disimpan 7 hari. Hanya
  interface yang alamatnya ada di jaringan terdokumentasi yang dibaca, dan hanya selebar jaringan itu.

## Jalur dan maintenance

- Kedua port jalur harus milik perangkat yang berbeda (422), dan satu port hanya boleh dipakai satu jalur (409).
- `status` jalur: `up`, `down`, `degraded` (satu sisi putus), atau `unknown` (ada sisi yang tidak terbaca).
- `maintenance_until` bernilai `null` bila tidak sedang maintenance. Selama maintenance, alert tetap dicatat tetapi
  pesan WhatsApp ditahan. Maintenance jalur menahan alert kedua portnya. Alert yang masih terbuka dikirim setelah
  maintenance berakhir.

## Kontrol port

Satu-satunya hal yang diubah NMS di perangkat: `disable` dan `enable` port yang dipilih admin. Baru untuk MikroTik di balik VPN
(`blocked`: `unsupported` atau `not_vpn`).

- Worker yang masuk lewat SSH port 22, memakai perintah tetap. Kunci host dari login pertama diingat; bila berubah, NMS menolak
  masuk sampai login-nya disimpan ulang.
- Password tidak pernah dikembalikan. `login` berisi `username`, `verified`, `tested_at`, dan `test_error`.
- Port menyala lagi sendiri setelah `minutes` lewat jadwal di perangkatnya. Mematikan port yang masih mati ditolak 409.
- `controllable` dan `off_until` ada di `/devices/{id}/interfaces` dan di kedua sisi `/links`. `off_until` `null` bila tidak
  sedang dimatikan dari NMS.
- `success: true` dengan `message` berarti perintahnya terkirim, tetapi hasilnya belum bisa dipastikan.
- Selama port mati, jalurnya masuk maintenance dan grup dikabari.

## Layanan

Diperiksa worker dari server NMS, bukan dari browser. `netwatch` diperiksa MikroTik, dan worker hanya membaca hasilnya.

| `kind` | `target` | Dianggap up bila |
| --- | --- | --- |
| `http` | URL `http://` atau `https://`, tanpa username dan password | status 200–299, atau sama dengan `expected_status`; berisi `keyword` bila diisi; sertifikat HTTPS sah kecuali `ignore_tls` |
| `tcp` | host atau IP, dengan `port` | koneksi terbuka |
| `ping` | host atau IP | ada jawaban |
| `netwatch` | `key` Netwatch di router `device_id` | MikroTik menyatakannya up |

- `interval_sec` 20–86400 (bawaan 60), `timeout_sec` 1–60 (bawaan 10) dan tidak melebihi interval, `retries` 0–5 (bawaan 1).
  Layanan baru dinyatakan `down` setelah semua cek ulang, berjarak 3 detik, juga gagal.
- Pengalihan diikuti paling banyak lima kali, kecuali `expected_status` berupa 3xx. `keyword` dicari di 1 MiB pertama.
- Alamat loopback, link-local (169.254.x.x), multicast, dan broadcast ditolak, juga bila didapat dari DNS atau pengalihan.
  Alamat LAN dan VPN diizinkan.
- `netwatch` dibuat lewat `POST /services/netwatch`, dan yang bisa diubah hanya `name` dan `enabled`. Dibaca lewat SNMP
  (`MIKROTIK-MIB::mtxrNetwatchTable`, RouterOS 7.25 ke atas) tiap 10 detik. `key` adalah namanya, atau jenis dan alamatnya
  bila tanpa nama; `ambiguous` bila dipakai beberapa Netwatch. `probe_kind` dan `probe_host` kosong bila sudah tidak ada di
  router. `last_loss_percent` dan `loss_percent` hanya terisi untuk jenis `icmp`.
- `status`: `unknown` sampai pemeriksaan pertama dan selama dijeda. `last_error` adalah sebab kegagalan terakhir.
- `uptime_24h`, `uptime_7d`, dan `uptime_30d` adalah persen pemeriksaan yang berhasil, `null` bila belum ada. `recent`: 50
  pemeriksaan terakhir, yang paling lama lebih dulu.
- Alert: `service_down` (`critical`), dan `certificate_expiry` untuk sertifikat yang habis dalam 14 hari (`warning`) atau
  7 hari (`critical`).
  Alert sertifikat yang tertutup sendiri (dijeda, atau server lain di alamat itu memakai sertifikat berbeda) dibuka lagi
  paling sering sekali sehari; yang sudah di-acknowledge atau diselesaikan pengguna tidak, sampai tingkatnya naik.
- Hasil tiap pemeriksaan disimpan selama `METRICS_RETENTION_DAYS`, sedangkan ringkasan per jam selama 400 hari.

## Notifikasi

- `provider`: `waha` (butuh `base_url`) atau `telegram` (butuh `secret`). `secret` dan `base_url` tidak pernah
  dikembalikan, hanya `has_secret` dan `has_base_url`. Mengganti `base_url` mewajibkan `secret` diisi ulang.
- `provider` `shelly` adalah sirine lewat relay: `target` berisi alamat relay tanpa `http://` (loopback dan link-local
  ditolak, juga bila didapat dari DNS), dan `siren` wajib diisi:
  `{output, seconds, triggers, quiet_from, quiet_to}`. `output` 0-7 (bawaan 0), `seconds` 5-120, dan `triggers` berisi
  `link_down`, `device_down`, `service_down`, atau `interface_down`. Jam tenang `HH:MM` menurut `APP_TIMEZONE`; keduanya
  `null` bila tidak dipakai. `base_url`, `session`, `secret`, dan `is_fallback` ditolak; `min_severity` tidak berpengaruh.
  Kanal lain menjawab `siren: null`.
- `session` hanya huruf, angka, `_`, dan `-`. `base_url` tidak boleh alamat 169.254.x.x.
- `is_fallback`: dipakai setelah kanal utama gagal dua kali, atau langsung bila gateway menolak pesannya.
- Status pesan: `pending`, `sent`, `failed` (akan diulang), `dead` (menyerah, atau ditolak gateway yang sedang siap). Mematikan kanal membuat antreannya `dead`.
  `skipped`: sirine sengaja tidak berbunyi, mis. di jam tenang; alasannya di `last_error`.
- `notifications` di `/dashboard/summary`: `{failed, dead, gateways, gateways_down, gateways_unchecked, sirens,
  sirens_down, sirens_unchecked}`; `dead`
  dihitung tujuh hari terakhir. `gateways` adalah kanal pesan yang aktif; nol berarti gangguan tidak dikirim ke
  mana pun. Sirine dihitung terpisah karena tidak menggantikan pesan.

## Metrik

Parameter `from`, `to`, dan `bucket` (`1m`, `5m`, `1h`, `1d`). Rentang paling lama 366 hari dan paling banyak 1500
titik. Bucket tanpa sampel tidak dikirim, jadi klien yang memutus garis grafiknya. `rx_bps` dan `tx_bps` bernilai
`null` bila laju tidak bisa dihitung, misalnya setelah perangkat reboot.

`GET /dashboard/traffic` memakai parameter yang sama. Worker mencatat jumlahnya sekali per menit dari sampel terbaru tiap
interface, dan tidak mencatat apa pun bila tidak ada sampel yang masih segar. `rx_bps_max` dan `tx_bps_max` adalah jumlah
tertinggi dalam bucket itu.

## Error

```json
{ "error": { "code": "validation", "message": "data tidak valid", "fields": { "snmp.community": "..." } } }
```

| Status | `code` |
| --- | --- |
| 400 | `bad_request` |
| 401 | `unauthorized` |
| 403 | `forbidden` |
| 404 | `not_found` |
| 405 | `method_not_allowed` |
| 409 | `conflict` |
| 422 | `validation`, dengan `fields` |
| 429 | `rate_limited`, dengan header `Retry-After` |
| 500 | `internal`; detailnya hanya di log |

## WebSocket

1. Ambil tiket lewat `POST /auth/ws-ticket`. Tiket berlaku 30 detik dan sekali pakai.
2. Buka `GET /ws` dengan subprotocol `["nms", "ticket.<tiket>"]`. Tiket tidak dikirim di URL supaya tidak masuk log.

Klien memilih topik dengan `{"type":"subscribe","topics":["dashboard","links","alerts","logs"]}`. Pilihan baru mengganti yang
lama dan dijawab `{"type":"subscribed","topics"}`; perintah yang salah dijawab `{"type":"error","message"}`. Tanpa
`subscribe`, semua topik dikirim kecuali `logs`.

Tiap koneksi menerima paling banyak 50 event per detik. Kelebihannya diganti satu `resync`, paling sering tiap 5 detik.

Pesan hanya penunjuk apa yang berubah. Klien mengambil datanya lewat REST, jadi hak akses tetap berlaku.

| Pesan | Topik | Artinya |
| --- | --- | --- |
| `{"type":"metrics","device_id"}` | dashboard | ada sampel baru |
| `{"type":"traffic"}` | dashboard | jumlah trafik semua interface baru dicatat, sekali per menit |
| `{"type":"device_status","device_id","status"}` | dashboard | status perangkat berubah |
| `{"type":"alerts","device_id"}` | alerts | alert perangkat ini berubah |
| `{"type":"service","service_id"}` | dashboard | layanan ini selesai diperiksa, atau pengaturannya berubah |
| `{"type":"service_alerts","service_id"}` | alerts | alert layanan ini berubah |
| `{"type":"system"}` | alerts | alert server NMS sendiri (disk atau backup) berubah |
| `{"type":"link_event","device_id","interface_id","state","source","at"}` | links | perangkat melaporkan port `up` atau `down` lewat `trap` atau `syslog`; belum diverifikasi. `interface_id` `null` bila portnya belum dikenal |
| `{"type":"link_status","link_id","status"}` | links | status jalur berubah, sudah diverifikasi ke kedua sisinya |
| `{"type":"ports","device_id"}` | links | port perangkat ini dimatikan atau dinyalakan dari NMS, atau izinnya berubah |
| `{"type":"notifications"}` | dashboard | antrean notifikasi atau keadaan gateway berubah |
| `{"type":"logs"}` | logs | ada log perangkat baru; paling sering sekali per detik |
| `{"type":"resync"}` | selalu | ada event yang mungkin terlewat; muat ulang semuanya |

## VPN

- `allowed_subnets` berupa IPv4 CIDR dengan alamat jaringan yang tepat, paling luas /8. Ditolak (422) bila termasuk
  127.0.0.0/8, 169.254.0.0/16, 0.0.0.0/0, atau multicast, atau bertumpang tindih dengan terowongan, site lain, maupun
  jaringan internal NMS.
- Tanpa `public_key`, NMS membuat kunci site dan menyimpannya terenkripsi hanya sampai site pertama kali tersambung.
  Setelah itu `has_private_key` menjadi `false` dan config hanya memuat petunjuk pengisian. Router baru memerlukan
  `{"regenerate_keys": true}`.
- Config ditolak (409) selama `endpoint_host` kosong.
- `connected` berarti ada handshake dalam 3 menit terakhir. `rx_bytes` dan `tx_bytes` dihitung dari sisi server sejak
  gateway terakhir menyala.
- Event WebSocket `{"type": "vpn"}`, topik `dashboard`: pengaturan atau sambungan site berubah.
- `POST /devices/{id}/test-snmp` untuk perangkat di balik VPN dijalankan worker. Bila worker tidak menjawab, `error.code`
  berisi `worker_unavailable`.
