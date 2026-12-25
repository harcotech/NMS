-- Satu baris per komponen NMS. Komponen dianggap mati bila last_heartbeat_at terlalu lama.
CREATE TABLE system_heartbeats (
    component         text PRIMARY KEY CHECK (length(component) BETWEEN 1 AND 64),
    status            text NOT NULL CHECK (status IN ('ok', 'degraded', 'down')),
    last_heartbeat_at timestamptz NOT NULL DEFAULT now(),
    details_json      jsonb NOT NULL DEFAULT '{}'
);
