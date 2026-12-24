-- Aturan global bawaan. Baris dengan device_id menimpanya untuk satu perangkat.
-- device_down: jumlah kegagalan berturut-turut. high_utilization: persen dari kecepatan link.
-- interface_errors: error dan discard per menit.
INSERT INTO alert_rules (device_id, rule_type, severity, threshold) VALUES
    (NULL, 'device_down', 'critical', 3),
    (NULL, 'interface_down', 'warning', NULL),
    (NULL, 'high_utilization', 'warning', 80),
    (NULL, 'interface_errors', 'warning', 60)
ON CONFLICT DO NOTHING;
