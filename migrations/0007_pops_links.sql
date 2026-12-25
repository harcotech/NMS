CREATE TABLE pops (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name       text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    code       text CHECK (length(code) BETWEEN 1 AND 32),
    location   text,
    notes      text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX pops_name_key ON pops (lower(name));
CREATE UNIQUE INDEX pops_code_key ON pops (lower(code));
CREATE TRIGGER pops_updated_at BEFORE UPDATE ON pops
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- POP yang masih punya perangkat tidak bisa dihapus.
ALTER TABLE devices
    ADD COLUMN pop_id uuid REFERENCES pops (id) ON DELETE RESTRICT,
    ADD COLUMN maintenance_until timestamptz;
CREATE INDEX devices_pop_id_idx ON devices (pop_id);

ALTER TABLE interfaces
    ADD COLUMN is_sfp boolean NOT NULL DEFAULT false,
    ADD COLUMN last_state_change_at timestamptz,
    -- Sasaran foreign key gabungan di network_links.
    ADD CONSTRAINT interfaces_id_device_key UNIQUE (id, device_id);

-- Pasangan port antar-switch, mis. POP Pamah -> POP Mahadir.
CREATE TABLE network_links (
    id                   uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name                 text NOT NULL CHECK (length(name) BETWEEN 1 AND 128),
    a_device_id          uuid NOT NULL,
    a_interface_id       uuid NOT NULL UNIQUE,
    b_device_id          uuid NOT NULL,
    b_interface_id       uuid NOT NULL UNIQUE,
    status               text NOT NULL DEFAULT 'unknown'
                         CHECK (status IN ('up', 'down', 'degraded', 'unknown')),
    notify_mode          text NOT NULL DEFAULT 'any_side_down'
                         CHECK (notify_mode IN ('both_down_only', 'any_side_down')),
    down_since           timestamptz,
    last_state_change_at timestamptz,
    flap_count_window    integer NOT NULL DEFAULT 0 CHECK (flap_count_window >= 0),
    suppressed_until     timestamptz,
    maintenance_until    timestamptz,
    enabled              boolean NOT NULL DEFAULT true,
    created_at           timestamptz NOT NULL DEFAULT now(),
    updated_at           timestamptz NOT NULL DEFAULT now(),
    CHECK (a_interface_id <> b_interface_id),
    CHECK (status <> 'down' OR down_since IS NOT NULL),
    -- Port harus benar-benar milik perangkat di sisinya.
    FOREIGN KEY (a_interface_id, a_device_id) REFERENCES interfaces (id, device_id) ON DELETE CASCADE,
    FOREIGN KEY (b_interface_id, b_device_id) REFERENCES interfaces (id, device_id) ON DELETE CASCADE
);
CREATE INDEX network_links_a_device_idx ON network_links (a_device_id);
CREATE INDEX network_links_b_device_idx ON network_links (b_device_id);
CREATE TRIGGER network_links_updated_at BEFORE UPDATE ON network_links
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- UNIQUE di atas hanya menjaga tiap sisi sendiri. Port sisi A satu jalur juga tidak boleh menjadi sisi B
-- jalur lain. Kunci mencegah dua transaksi bersamaan saling tidak melihat.
CREATE FUNCTION network_links_one_link_per_port() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(hashtext('network_links'));
    IF EXISTS (
        SELECT FROM network_links
        WHERE id <> NEW.id
          AND (a_interface_id = NEW.b_interface_id OR b_interface_id = NEW.a_interface_id)
    ) THEN
        RAISE EXCEPTION 'port sudah dipakai jalur lain'
            USING ERRCODE = 'unique_violation', CONSTRAINT = 'network_links_one_link_per_port';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER network_links_one_link_per_port
    BEFORE INSERT OR UPDATE OF a_interface_id, b_interface_id ON network_links
    FOR EACH ROW EXECUTE FUNCTION network_links_one_link_per_port();

-- device_id tetap wajib; alert jalur menunjuk salah satu sisinya dan link_id.
ALTER TABLE alerts ADD COLUMN link_id uuid REFERENCES network_links (id) ON DELETE SET NULL;
CREATE INDEX alerts_link_time_idx ON alerts (link_id, triggered_at DESC);
