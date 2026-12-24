CREATE TABLE alerts (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id       uuid NOT NULL REFERENCES devices (id) ON DELETE CASCADE,
    interface_id    uuid REFERENCES interfaces (id) ON DELETE SET NULL,
    rule_type       text NOT NULL,
    severity        text NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    status          text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'acknowledged', 'resolved')),
    message         text NOT NULL,
    dedup_key       text NOT NULL,
    triggered_at    timestamptz NOT NULL DEFAULT now(),
    acknowledged_by uuid REFERENCES users (id) ON DELETE SET NULL,
    acknowledged_at timestamptz,
    resolved_at     timestamptz,
    CHECK ((status = 'resolved') = (resolved_at IS NOT NULL))
);
-- Satu alert aktif per kondisi. Yang sudah di-acknowledge masih aktif, jadi tidak dibuat ulang.
CREATE UNIQUE INDEX alerts_active_dedup_key ON alerts (dedup_key) WHERE status <> 'resolved';
CREATE INDEX alerts_status_time_idx ON alerts (status, triggered_at DESC);
CREATE INDEX alerts_device_time_idx ON alerts (device_id, triggered_at DESC);
CREATE INDEX alerts_interface_id_idx ON alerts (interface_id);

-- device_id NULL = aturan global; baris per perangkat menimpanya.
CREATE TABLE alert_rules (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    device_id  uuid REFERENCES devices (id) ON DELETE CASCADE,
    rule_type  text NOT NULL,
    severity   text NOT NULL CHECK (severity IN ('info', 'warning', 'critical')),
    threshold  double precision,
    enabled    boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE NULLS NOT DISTINCT (device_id, rule_type)
);
CREATE TRIGGER alert_rules_updated_at BEFORE UPDATE ON alert_rules
    FOR EACH ROW EXECUTE FUNCTION set_updated_at();
