# Kontrak API dan WebSocket

Semua path diawali `/api/v1`. Isi permintaan dan jawaban berupa JSON, waktu memakai RFC 3339 (UTC), dan isi
permintaan dibatasi 64 KiB. Tipe lengkap tiap objek ada di `frontend/src/lib/api.ts`.

## Autentikasi

- `Authorization: Bearer <access_token>`, berlaku 15 menit.
- Refresh token hanya ada di cookie `HttpOnly` dan diganti setiap kali dipakai. Token yang dipakai dua kali menutup
  semua sesi user itu, jadi klien tidak boleh menukar token yang sama secara bersamaan.
- Role: `viewer` (melihat), `operator` (mengelola pemantauan dan alert), `admin` (semua).

| Endpoint | Role | Keterangan |
| --- | --- | --- |
| `GET /health` | publik | 503 bila database mati |
| `POST /auth/login` | publik | `{username, password}` menjadi `Session` |
| `POST /auth/refresh` | cookie | `Session` baru |
| `POST /auth/logout` | cookie | menutup sesi ini |
| `GET /auth/me` | semua | user yang sedang login |
| `POST /auth/ws-ticket` | semua | `{ticket, expires_in}` |
| `GET, POST /users` | admin | daftar, buat |
| `PATCH, DELETE /users/{id}` | admin | ubah, hapus |
| `GET /devices` | semua | `search`, `status`, `limit`, `offset` |
| `POST /devices` | admin | `DeviceInput` |
| `GET /devices/{id}` | semua | kredensial SNMP hanya berupa ringkasan |
| `PATCH /devices/{id}` | operator | `hostname_or_ip`, `snmp_port`, dan `snmp` khusus admin |
| `DELETE /devices/{id}` | admin | riwayat metrik dan alert ikut terhapus |
| `POST /devices/{id}/test-snmp` | operator | selalu 200; hasilnya di `success` dan `error` |
| `GET /devices/{id}/interfaces` | semua | `limit`, `offset`; memuat sampel terakhir |
| `GET /devices/{id}/metrics` | semua | ketersediaan dan waktu respons |
| `PATCH /interfaces/{id}` | operator | `{is_monitored}` |
| `GET /interfaces/{id}/metrics` | semua | trafik, error, discard |
| `GET /dashboard/summary` | semua | KPI dan interface paling sibuk |
| `GET /reports/availability` | semua | `from`, `to`; ketersediaan dan jumlah gangguan tiap perangkat |
| `GET /alerts` | semua | `status`, `severity`, `device_id`, `limit`, `offset` |
| `POST /alerts/{id}/acknowledge` | operator | |
| `POST /alerts/{id}/resolve` | operator | |

Daftar menjawab `{items, total}`. `status=active` pada alert berarti `open` atau `acknowledged`.

## Metrik

Parameter `from`, `to`, dan `bucket` (`1m`, `5m`, `1h`, `1d`). Rentang paling lama 366 hari dan paling banyak 1500
titik. Bucket tanpa sampel tidak dikirim, jadi klien yang memutus garis grafiknya. `rx_bps` dan `tx_bps` bernilai
`null` bila laju tidak bisa dihitung, misalnya setelah perangkat reboot.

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

Pesan hanya penunjuk apa yang berubah. Klien mengambil datanya lewat REST, jadi hak akses tetap berlaku.

| Pesan | Artinya |
| --- | --- |
| `{"type":"metrics","device_id"}` | ada sampel baru |
| `{"type":"device_status","device_id","status"}` | status perangkat berubah |
| `{"type":"alerts","device_id"}` | alert perangkat ini berubah |
| `{"type":"resync"}` | ada event yang mungkin terlewat; muat ulang semuanya |
