# Uji beban, dijalankan oleh `run.sh beban` di tengah stack yang sudah hidup. Hasilnya angka, bukan lolos/gagal,
# kecuali kabar jalur putus yang wajib tetap sampai.
echo "== Beban: semua container dibatasi ke 2 inti CPU"
for id in $("${compose[@]}" ps -q postgres api worker collector frontend); do docker update --cpuset-cpus 0-1 "$id" >/dev/null; done
usage() { docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' $("${compose[@]}" ps -q postgres api worker collector); }
sql() { "${compose[@]}" exec -T postgres psql -qAt -U nms -d nms "$@"; }

rows=${LOG_ROWS:-200000}
echo "== Mengisi $rows log"
start=$(date +%s)
sql -c "INSERT INTO device_logs (device_id, source_ip, severity, message, received_at)
  SELECT d.id, '10.0.0.1', n % 8, 'interface ether' || n % 48 || ' ' || md5(n::text) || ' link up', now() - random() * interval '1 minute'
  FROM generate_series(1, $rows) n, (SELECT id FROM devices ORDER BY name LIMIT 1) d" -c "ANALYZE device_logs"
echo "selesai dalam $(($(date +%s) - start)) detik; ukuran database $(sql -c "SELECT pg_size_pretty(pg_database_size('nms'))")"
NODE_EXTRA_CA_CERTS="$(native "$work/tls/fullchain.pem")" node deploy/smoke/load.mjs

# Perubahan dari langkah sebelumnya jangan dihitung sebagai flapping, yang menahan pesan UP/DOWN.
sql -c "UPDATE network_link_events SET at = at - interval '10 minutes'"
echo "== Banjir syslog 30 detik, 5.000 pesan per detik, sambil jalur putus"
before=$(sql -c "SELECT count(*) FROM device_logs")
"${compose[@]}" exec -T waha node -e '
  const s = require("dgram").createSocket("udp4"); let sent = 0
  const t = setInterval(() => { for (let i = 0; i < 100; i++) s.send("<30>banjir " + sent++, 5514, "collector") }, 20)
  setTimeout(() => { clearInterval(t); setTimeout(() => { console.log("terkirim", sent); s.close() }, 500) }, 30000)' &
storm=$!
sleep 8; usage
start=$(date +%s%3N)
link_to down
echo "jalur putus sampai WhatsApp $(($(messages | grep -F '[DOWN] Jalur' | tail -1 | cut -d' ' -f2) - start)) ms sejak port diputus, termasuk waktu docker exec"
usage
wait $storm
sleep 3
echo "tersimpan $(($(sql -c "SELECT count(*) FROM device_logs") - before)) log"
link_to up
echo "LOLOS jalur putus tetap dikabarkan saat banjir log"
