-- Router dengan VPN atau PPP mendapat baris interface baru tiap kali kliennya tersambung ulang. Indeks ini dipakai
-- untuk mencari baris lain bernama sama, yang tanpa indeks berarti membaca semua baris untuk tiap baris.
CREATE INDEX interfaces_label_idx
    ON interfaces (device_id, lower(coalesce(session_name, if_name, if_descr)));
