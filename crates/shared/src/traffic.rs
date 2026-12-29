//! Trafik gabungan semua interface.

/// Sampel terbaru tiap interface, hanya bila masih segar (dua interval polling). Dipakai API dan worker, supaya
/// angka di kartu dan grafik dashboard dihitung dengan cara yang sama.
#[macro_export]
macro_rules! fresh_samples {
    ($select:literal, $tail:literal) => {
        concat!(
            "SELECT ",
            $select,
            " FROM devices d
              JOIN interfaces i ON i.device_id = d.id AND i.is_monitored
              CROSS JOIN LATERAL (
                  SELECT rx_bps, tx_bps FROM interface_metrics
                  WHERE interface_id = i.id
                    AND collected_at > now() - make_interval(secs => 2 * d.poll_interval_sec + 60)
                  ORDER BY collected_at DESC LIMIT 1
              ) m
              WHERE d.enabled AND d.status = 'up' ",
            $tail
        )
    };
}
