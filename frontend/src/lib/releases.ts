export interface Release {
  /** `vX.Y.Z` seperti hitungan `deploy.sh`, atau keterangan untuk masa sebelum NMS bernomor. */
  version: string
  /** Tanggal push ke GitHub, bukan tanggal pasang di server. */
  date: string
  title: string
  features: string[]
}

/**
 * Terbaru di atas. Tambahkan isinya di commit yang sama dengan fiturnya; test menolak bila `X.Y` di `deploy/version`
 * belum ada di sini. Daftar ini ikut dibangun bersama halamannya, jadi isinya selalu yang sudah terpasang.
 */
export const RELEASES: Release[] = [
  {
    version: 'v1.11.0',
    date: '2 Jan 2027',
    title: 'Dokumentasi alamat IP',
    features: [
      'Menu Alamat IP: peta tiap jaringan yang menunjukkan IP terpakai, kosong, dan yang belum dicatat.',
      'Perangkat yang dipantau NMS terisi otomatis. Perangkat lain, misalnya CCTV dan access point, dicatat beserta jenis, lokasi, dan catatannya.',
      'IP yang aktif di jaringan tetapi belum ada catatannya ditandai kuning, lengkap dengan alamat MAC-nya.',
      'Jaringan dari menu VPN / Site langsung tersedia. Admin bisa mengubah, operator hanya melihat.',
    ],
  },
  {
    version: 'v1.10.10',
    date: '2 Jan 2027',
    title: 'Keterangan port tampil di lebih banyak tempat',
    features: [
      'Keterangan port yang ditulis di perangkat, misalnya "Arah POP A", sekarang tampil di panel Redaman SFP dashboard, halaman Jalur, judul grafik, dan dashboard teknisi.',
    ],
  },
  {
    version: 'v1.10.9',
    date: '2 Jan 2027',
    title: 'Redaman Zyxel terbaca, dan alert paket rusak lebih tepat',
    features: [
      'Redaman dan suhu SFP Zyxel MGS3520 sekarang benar-benar terbaca. Sebelumnya switch itu terlalu lambat menjawab, sehingga hasilnya dibuang.',
      'Suhu modul SFP tampil di tabel Interface, di sebelah redamannya.',
      'Paket rusak (error) dan paket dibuang (discard) sekarang dua alert terpisah, lengkap dengan arahnya: masuk atau keluar.',
      'Keduanya dinilai dari persentase paket di port itu, bukan jumlahnya. Port yang ramai tidak lagi memicu alert hanya karena angkanya besar.',
      'Interface VLAN seperti VLAN-IF28 tidak lagi ikut dinilai, karena hitungannya mengulang port fisiknya.',
      'Router dengan banyak klien VPN atau PPP tidak lagi makin lambat dibuka: sesi lama yang sudah digantikan dihapus otomatis setelah masa simpan data (bawaan 30 hari).',
    ],
  },
  {
    version: 'v1.10.8',
    date: '2 Jan 2027',
    title: 'Log mudah dibaca, dan Zyxel MGS3520 terbaca lengkap',
    features: [
      'Halaman Log menuliskan kejadian yang dikenali sebagai kalimat biasa, misalnya "Port sfp1 putus" atau "admin masuk lewat Winbox". Tulisan asli perangkat tetap bisa dilihat lewat tombol "Teks asli".',
      'Log Zyxel MGS3520 terbaca rapi. Kata sandi dan community yang diketik di switch itu disamarkan sebelum disimpan.',
      'CPU, RAM, dan redaman SFP Zyxel MGS3520 sekarang terbaca, lengkap dengan grafik dan alertnya.',
      'Kecepatan port sekarang terbaca di switch yang mengirimnya sebagai teks, misalnya Zyxel MGS3520, sehingga alert pemakaian di atas 80% ikut bekerja di sana.',
    ],
  },
  {
    version: 'v1.10.7',
    date: '2 Jan 2027',
    title: 'Pantauan MikroTik tidak tersangkut setelah internet putus',
    features: [
      'Perintah siap pakai di jendela "Dari MikroTik" sekarang memeriksa port 443, bukan ping, supaya statusnya pulih sendiri begitu internet kembali. Angka loss hanya ada pada tujuan yang memakai ping.',
    ],
  },
  {
    version: 'v1.10.6',
    date: '2 Jan 2027',
    title: 'Redaman hanya menampilkan port SFP yang aktif',
    features: [
      'Port SFP yang tidak tersambung tidak lagi tampil di dashboard, dashboard teknisi, dan halaman Redaman. Jumlahnya tetap disebut, dan di halaman Redaman bisa ditampilkan lagi.',
      'Port yang dipakai sebuah jalur tetap tampil walau sedang down.',
    ],
  },
  {
    version: 'v1.10.5',
    date: '2 Jan 2027',
    title: 'Dashboard lebih rapi, dan pantauan sosmed',
    features: [
      'Dashboard tanpa kotak kosong: panel yang belum ada datanya cukup disebut di satu baris, dan keadaan NMS tampil di samping status layanan.',
      'Redaman SFP tampil sebaris penuh dengan nama port yang utuh.',
      'Jendela "Dari MikroTik" menyediakan TikTok, YouTube, Instagram, Facebook, dan WhatsApp. Yang sudah ada di router tidak ditawarkan lagi.',
    ],
  },
  {
    version: 'v1.10.4',
    date: '2 Jan 2027',
    title: 'Kartu perangkat lebih ringkas',
    features: [
      'CPU, RAM, dan suhu tampil sebagai meter, dan seluruh kartu bisa diklik untuk membuka detailnya.',
      'Perangkat yang normal berwarna tenang. Yang down berwarna merah beserta kapan terakhir terlihat, dan yang sedang maintenance berwarna kuning.',
    ],
  },
  {
    version: 'v1.10.3',
    date: '2 Jan 2027',
    title: 'Halaman Layanan lebih ringkas',
    features: [
      'Tiap layanan cukup satu baris: riwayat, waktu respons, packet loss, persentase 24 jam dan 30 hari, lalu status.',
      'Dikelompokkan menurut tempat pemeriksaannya, yaitu server NMS dan tiap router MikroTik. Kelompok bisa ditutup, dan yang terganggu naik ke atas.',
    ],
  },
  {
    version: 'v1.10.2',
    date: '2 Jan 2027',
    title: 'Status layanan lebih ringkas',
    features: [
      'Tiap layanan cukup satu baris dengan balok yang ramping. Yang normal berwarna tenang, yang terganggu menonjol.',
      'Status layanan berdampingan dengan alert aktif, dan grafik waktu respons berdampingan dengan grafik trafik.',
    ],
  },
  {
    version: 'v1.10.1',
    date: '2 Jan 2027',
    title: 'Dashboard lebih jelas',
    features: [
      'Status layanan dan riwayat jalur tampil sebagai deretan balok. Gangguan beberapa detik pun terlihat sebagai satu balok merah.',
      'Waktu respons terakhir tampil di samping nama layanan.',
      'Kartu angka di atas mendapat warna menurut keadaannya dan garis perbandingan up dan down.',
    ],
  },
  {
    version: 'v1.10.0',
    date: '2 Jan 2027',
    title: 'Disable dan Enable port MikroTik lewat SSH',
    features: [
      'Port MikroTik bisa dimatikan dan dinyalakan dari halaman perangkat dan halaman jalur, hanya oleh admin dan operator.',
      'NMS masuk ke perangkatnya lewat SSH melalui VPN site. Login-nya cukup disimpan sekali, terenkripsi.',
      'Hanya port yang dicentang admin yang punya tombolnya. Tidak ada lagi perintah yang ditempel per port.',
      'Bila lupa di-Enable, perangkatnya menyalakan port sendiri setelah 60 menit. Grup WhatsApp dikabari saat mati dan menyala.',
    ],
  },
  {
    version: 'v1.9.1',
    date: '2 Jan 2027',
    title: 'Fitur Atur OTDR dihapus',
    features: [
      'Tombol Atur OTDR, Matikan untuk OTDR, dan semua data serta kata sandinya dihapus dari NMS.',
      'NMS kembali hanya membaca perangkat; tidak ada lagi perintah yang mengubah MikroTik.',
    ],
  },
  {
    version: 'v1.9.0',
    date: '1 Jan 2027',
    title: 'Matikan port untuk OTDR',
    features: [
      'Port MikroTik bisa dimatikan sementara dari NMS supaya serat yang sedang menyala aman diukur dengan OTDR.',
      'Port menyala lagi sendiri setelah 60 menit, juga bila NMS mati atau MikroTik-nya dinyalakan ulang.',
      'Hanya port yang dipilih admin lewat Atur OTDR. Tombolnya untuk admin dan operator; teknisi melihat statusnya.',
      'Grup WhatsApp dikabari siapa yang mematikan dan kapan port menyala lagi, dan notifikasi jalurnya ditahan selama itu.',
    ],
  },
  {
    version: 'v1.8.2',
    date: '1 Jan 2027',
    title: 'Halaman Log yang lebih jelas',
    features: [
      'Tingkat log MikroTik (info, peringatan, error, kritis) dibaca dari pesannya, termasuk untuk log yang sudah tersimpan.',
      'Tiap log diberi warna menurut tingkatnya, dikelompokkan per tanggal, dan port yang down atau up langsung terlihat.',
      'Saat log membanjir, pesan error dari MikroTik tidak ikut terbuang.',
    ],
  },
  {
    version: 'v1.8.1',
    date: '1 Jan 2027',
    title: 'Batas redaman otomatis',
    features: [
      'Tombol Isi batas otomatis di menu Redaman mengisi batas semua port yang masih kosong dari RX normalnya.',
      'Atur batas di tiap port punya tombol Isi dari nilai normal, dan angkanya bisa diubah sebelum disimpan.',
    ],
  },
  {
    version: 'v1.8.0',
    date: '31 Des 2026',
    title: 'Penjaga dan backup di luar server',
    features: [
      'Penjaga di server lain memeriksa NMS tiap menit dan mengabari grup WhatsApp bila NMS mati, lalu saat pulih.',
      'Backup dan pengaturan NMS tersalin otomatis ke server lain dalam keadaan terenkripsi.',
      'Bila server rusak, NMS bisa dipulihkan di server baru dengan satu perintah.',
    ],
  },
  {
    version: 'v1.7.2',
    date: '31 Des 2026',
    title: 'Dashboard bergaya Grafana',
    features: [
      'Dashboard menampilkan status tiap layanan sepanjang waktu, persentase uptime, dan sebab gangguannya.',
      'Grafik waktu respons semua layanan dalam satu panel; klik namanya untuk melihat satu layanan saja.',
      'Satu pilihan rentang waktu, 15 menit sampai 7 hari, berlaku untuk semua grafik dan diingat di browser.',
      'Panel lebih rapat dan lebih lebar, cocok untuk monitor atau TV di ruang NOC.',
    ],
  },
  {
    version: 'v1.7.0',
    date: '30 Des 2026',
    title: 'Pemantauan OLT dan ONU',
    features: [
      'Port PON dan uplink OLT dipantau seperti port switch: status, trafik, dan alert saat putus.',
      'ONU pelanggan tidak lagi dianggap port, jadi modem yang dimatikan tidak mengirim alert.',
      'Alert ke grup saat 5 ONU atau lebih di satu PON putus bersamaan.',
      'Halaman perangkat dan dashboard teknisi menampilkan ONU yang online dan offline per PON.',
    ],
  },
  {
    version: 'v1.6.0',
    date: '30 Des 2026',
    title: 'CPU, RAM, dan suhu perangkat',
    features: [
      'CPU, RAM, dan suhu tampil di halaman perangkat, lengkap dengan grafiknya.',
      'Alert ke grup saat CPU rata-rata 5 menit atau RAM mencapai 90%, atau suhu mencapai 80 °C.',
      'Batasnya bisa diubah atau dimatikan per perangkat lewat tombol Atur batas.',
      'Dashboard menampilkan perangkat yang paling dekat ke batasnya, dan teknisi juga bisa melihat angkanya.',
    ],
  },
  {
    version: 'v1.5.0',
    date: '30 Des 2026',
    title: 'Pembaruan lebih cepat',
    features: [
      'NMS dirakit di GitHub, jadi server cukup mengunduh hasilnya dan tidak lagi terbebani.',
      'Menu Pembaruan memberi tahu bila versi baru masih dirakit.',
      'Jendela Pantau dari MikroTik tidak lagi terpotong.',
    ],
  },
  {
    version: 'v1.4.1',
    date: '30 Des 2026',
    title: 'Riwayat versi',
    features: ['Menu Pembaruan menampilkan fitur yang ditambahkan di tiap versi.'],
  },
  {
    version: 'v1.4.0',
    date: '30 Des 2026',
    title: 'Cek upstream dari MikroTik',
    features: [
      'Hasil ping, DNS, dan port dari Netwatch MikroTik (RouterOS 7.25 ke atas) tampil di menu Layanan.',
      'Grafik latensi dan packet loss per tujuan.',
      'Pesan [DOWN] dan [UP] menyebut nama router dan jumlah tujuan yang down.',
    ],
  },
  {
    version: 'v1.3.0',
    date: '30 Des 2026',
    title: 'Sirine',
    features: [
      'Sirine berbunyi lewat relay Shelly di jaringan lokal saat ada gangguan.',
      'Pemicu, lama bunyi, dan jam tenang bisa diatur di menu Notifikasi.',
    ],
  },
  {
    version: 'v1.2.0',
    date: '30 Des 2026',
    title: 'Dashboard ala Grafana dan penjaga disk',
    features: [
      'Dashboard menampilkan grafik trafik total, pita waktu 24 jam tiap jalur, dan meter redaman SFP.',
      'Sisa pembaruan lama dibersihkan otomatis, dan ukuran log serta backup dibatasi.',
      'Peringatan saat disk server hampir penuh.',
    ],
  },
  {
    version: 'v1.1.0',
    date: '29 Des 2026',
    title: 'Pemantauan layanan',
    features: [
      'Website, port, dan ping diperiksa otomatis, lengkap dengan riwayat, uptime, dan waktu respons.',
      'Pesan [DOWN] dan [UP] untuk tiap layanan.',
      'Peringatan saat sertifikat HTTPS tersisa 14 dan 7 hari.',
    ],
  },
  {
    version: 'v1.0.0',
    date: '26 Des 2026',
    title: 'Nomor versi',
    features: ['Menu Pembaruan menampilkan nomor versi, bukan lagi kode commit.'],
  },
  {
    version: 'Sebelum v1.0.0',
    date: '26 Des 2026',
    title: 'Alert langsung, teknisi, dan pembaruan dari web',
    features: [
      'Pembaruan NMS dari web, tanpa membuka server.',
      'Dashboard khusus teknisi yang hanya bisa dilihat.',
      'Alert langsung terkirim saat interface yang dipantau down, dengan judul [DOWN] dan [UP].',
      'Sesi VPN MikroTik yang tersambung ulang tidak lagi tampil dobel.',
      'Grafik trafik dan redaman dengan pilihan waktu, ringkasan Min/Maks, dan tombol PNG.',
      'Laporan dan CSV memakai zona waktu server.',
      'Status gateway notifikasi yang sebenarnya di dashboard.',
    ],
  },
  {
    version: 'Sebelum v1.0.0',
    date: '25 Des 2026',
    title: 'Versi pertama',
    features: [
      'Pemantauan perangkat lewat SNMP, alert, laporan, dan notifikasi WhatsApp.',
      'Pemasangan lewat satu skrip dengan HTTPS.',
      'Tampilan dengan mode gelap, kartu perangkat, dan grafik yang bisa di-zoom.',
      'Jalur antar-POP, redaman SFP, log terpusat, dan notifikasi cadangan lewat Telegram.',
      'Pengelolaan VPN / Site (WireGuard).',
      'Interface dinamis MikroTik tidak lagi dobel, dan polling 1 menit tetap terjadwal.',
    ],
  },
]
