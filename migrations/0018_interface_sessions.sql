-- MikroTik menamai sesi VPN/PPP kedua dari user yang sama `<l2tp-NAMA-1>`. Bila sesi lamanya lalu hilang, sesi itu
-- sebenarnya penggantinya. session_name berisi nama sesi asalnya; NULL berarti memakai nama interface sendiri.
ALTER TABLE interfaces
    ADD COLUMN session_name text,
    -- Kapan interface ini muncul di perangkat; diisi ulang bila hilang lalu muncul lagi.
    ADD COLUMN appeared_at timestamptz NOT NULL DEFAULT now();

UPDATE interfaces i SET appeared_at = coalesce(
    (SELECT m.collected_at FROM interface_metrics m WHERE m.interface_id = i.id
     ORDER BY m.collected_at LIMIT 1),
    i.last_seen_at, i.appeared_at);
