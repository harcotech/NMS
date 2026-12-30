-- Netwatch di MikroTik: tujuan yang diperiksa dari sisi router, dibaca lewat SNMP (RouterOS 7.25 ke atas).

-- Yang terbaca di tiap router, supaya bisa dipilih di web. Diganti mengikuti isi router.
CREATE TABLE netwatch_probes (
    device_id uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    -- Namanya di MikroTik; tanpa nama, jenis dan tujuannya.
    key       text NOT NULL,
    kind      text NOT NULL
              CHECK (kind IN ('simple', 'icmp', 'tcp', 'http', 'https', 'dns', 'other')),
    host      text NOT NULL,
    status    text NOT NULL CHECK (status IN ('unknown', 'up', 'down')),
    -- Lebih dari satu berarti tidak jelas mana yang dimaksud, jadi tidak bisa dipantau.
    copies    integer NOT NULL CHECK (copies > 0),
    PRIMARY KEY (device_id, key)
);

-- Untuk jenis netwatch, `target` berisi netwatch_probes.key di perangkat itu.
ALTER TABLE services
    DROP CONSTRAINT services_kind_check,
    ADD CONSTRAINT services_kind_check CHECK (kind IN ('http', 'tcp', 'ping', 'netwatch')),
    ADD COLUMN device_id uuid REFERENCES devices (id) ON DELETE CASCADE,
    ADD COLUMN last_loss_percent double precision,
    ADD CONSTRAINT services_device_check CHECK ((kind = 'netwatch') = (device_id IS NOT NULL));
CREATE UNIQUE INDEX services_netwatch_key ON services (device_id, target) WHERE device_id IS NOT NULL;

-- Hanya dari Netwatch jenis icmp.
ALTER TABLE service_checks ADD COLUMN loss_percent double precision;
