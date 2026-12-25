-- Keadaan SFP terakhir. Nilai NULL berarti tidak dilaporkan perangkat, bukan nol.
CREATE TABLE interface_optics (
    interface_id    uuid PRIMARY KEY REFERENCES interfaces (id) ON DELETE CASCADE,
    sfp_vendor      text,
    sfp_part_number text,
    sfp_serial      text,
    wavelength_nm   real CHECK (wavelength_nm > 0),
    temperature_c   real,
    voltage_v       real,
    tx_bias_ma      real,
    tx_power_dbm    real,
    rx_power_dbm    real,
    -- Batas berbeda tiap tipe SFP. NULL berarti tidak diperiksa.
    rx_warn_low_dbm real,
    rx_crit_low_dbm real,
    is_supported    boolean NOT NULL,
    updated_at      timestamptz NOT NULL DEFAULT now(),
    CHECK (rx_crit_low_dbm <= rx_warn_low_dbm)
);
CREATE TRIGGER interface_optics_updated_at BEFORE UPDATE ON interface_optics
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();

CREATE TABLE interface_optics_metrics (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    interface_id  uuid NOT NULL REFERENCES interfaces (id) ON DELETE CASCADE,
    collected_at  timestamptz NOT NULL,
    temperature_c real,
    voltage_v     real,
    tx_bias_ma    real,
    tx_power_dbm  real,
    rx_power_dbm  real
);
CREATE INDEX interface_optics_metrics_interface_time_idx
    ON interface_optics_metrics (interface_id, collected_at DESC);
CREATE INDEX interface_optics_metrics_time_brin ON interface_optics_metrics USING brin (collected_at);
