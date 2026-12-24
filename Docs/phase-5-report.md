# Laporan Phase 5: Frontend

Tanggal: 2026-12-24.

## Ringkasan

- Login, pemulihan sesi, logout, dan menu sesuai role.
- Halaman Dashboard, Perangkat, detail perangkat dengan grafik trafik, Alert, dan Pengguna.
- Data diperbarui lewat WebSocket. Bila koneksinya putus, indikator berubah dan data diambil tiap 30 detik.
- Access token hanya di memori; refresh token di cookie `HttpOnly`. Penukaran token dikunci antartab, karena token yang
  dipakai dua kali menutup semua sesi.
- Garis grafik terputus saat sampel hilang, dan datanya bisa dilihat sebagai tabel.

## Berkas

`frontend/`: `src/pages/`, `src/components/`, `src/lib/`. Komponen di `src/components/ui/` berasal dari shadcn/ui.

## Hasil verifikasi

- `tsc`, `oxlint --deny-warnings` (termasuk larangan `any`), dan `npm run build`: lolos.
- 9 test lolos: penukaran token sekali untuk banyak permintaan, tidak berputar saat server terus menolak, isi formulir
  perangkat, celah grafik, format angka, dan pemetaan event.
- `npm install`: 0 kerentanan.
- Uji di browser dengan API, worker, dan net-snmp (SNMPv3):
  - password salah ditolak; login, muat ulang halaman, dan logout benar
  - alamat perangkat yang salah ditampilkan di fieldnya; perangkat baru menjadi Up tanpa memuat ulang halaman
  - uji SNMP 38 ms, grafik dan tooltip tampil
  - simulator dimatikan: alert muncul sendiri setelah sekitar 21 detik, lalu diakui
  - role `viewer` tidak melihat menu Pengguna maupun tombol ubah
  - server dimatikan: indikator berubah menjadi Terputus dan data terakhir tetap tampil
  - tampilan 375 px bisa dipakai; tabel digeser ke samping

Yang diperbaiki dari uji browser: urutan legenda, label sumbu waktu, dan titik tunggal yang tidak terlihat.

## Risiko dan TODO

- Tampilan role `operator` belum dicoba di browser; pembatasannya di server sudah diuji di Phase 2 dan 4.
- Berkas JavaScript utama 570 kB (184 kB setelah gzip). Pustaka grafik sudah dipisah.
