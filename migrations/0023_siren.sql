-- Sirine: relay di jaringan lokal (API lokal Shelly) yang dinyalakan saat ada yang down, lalu mati sendiri
-- lewat timer di relay itu. `target` berisi alamat relay.
ALTER TABLE notification_channels
    DROP CONSTRAINT notification_channels_provider_check,
    ADD CONSTRAINT notification_channels_provider_check
        CHECK (provider IN ('waha', 'evolution', 'fonnte', 'wablas', 'telegram', 'shelly')),
    -- Bunyi tidak bisa menggantikan pesan yang gagal terkirim.
    ADD CONSTRAINT notification_channels_siren_check CHECK (NOT (provider = 'shelly' AND is_fallback));

CREATE TABLE notification_sirens (
    channel_id uuid PRIMARY KEY REFERENCES notification_channels (id) ON DELETE CASCADE,
    -- Nomor keluaran relay, mulai dari 0.
    output     smallint NOT NULL DEFAULT 0 CHECK (output BETWEEN 0 AND 7),
    seconds    smallint NOT NULL DEFAULT 30 CHECK (seconds BETWEEN 5 AND 120),
    triggers   text[] NOT NULL DEFAULT '{link_down,device_down,service_down}'
        CHECK (cardinality(triggers) > 0
               AND triggers <@ '{link_down,device_down,service_down,interface_down}'),
    -- Jam tenang menurut APP_TIMEZONE; boleh melewati tengah malam.
    quiet_from time,
    quiet_to   time,
    CHECK ((quiet_from IS NULL) = (quiet_to IS NULL)),
    CHECK (quiet_from <> quiet_to)
);

-- skipped: sengaja tidak dikirim, mis. sirine di jam tenang. Alasannya di last_error.
ALTER TABLE notification_outbox
    DROP CONSTRAINT notification_outbox_status_check,
    ADD CONSTRAINT notification_outbox_status_check
        CHECK (status IN ('pending', 'sent', 'failed', 'dead', 'skipped'));

-- Kanal pesan memilih menurut tingkat, sirine menurut jenis gangguannya.
CREATE FUNCTION notification_wanted(min_severity text, triggers text[], severity text, rule_type text)
RETURNS boolean LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        WHEN triggers IS NULL
            THEN array_position(ARRAY['info', 'warning', 'critical'], min_severity)
                 <= array_position(ARRAY['info', 'warning', 'critical'], severity)
        -- Jalur yang naik-turun termasuk gangguan jalur.
        ELSE replace(rule_type, 'link_flapping', 'link_down') = ANY (triggers)
    END
$$;
