//! Kondisi jaringan buruk tiruan dan pengukur blocking runtime.

use std::cell::Cell;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::time::Instant;

use crate::BoxError;

/// Soket yang menerima paket tetapi tidak pernah membalas (perangkat mati).
pub async fn black_hole() -> Result<(UdpSocket, SocketAddr), BoxError> {
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    let addr = socket.local_addr()?;
    Ok((socket, addr))
}

/// Proxy yang menahan balasan pertama selama `delay`.
pub async fn delay_first_reply(
    upstream: SocketAddr,
    delay: Duration,
) -> Result<SocketAddr, BoxError> {
    proxy(upstream, Some(delay), |_| ()).await
}

/// Proxy yang mengubah tag Gauge32 bernilai 2 menjadi UInteger32 (0x47), tipe
/// lawas yang masih bisa dikirim perangkat tua tetapi ditolak oleh agen uji.
pub async fn legacy_type_proxy(upstream: SocketAddr) -> Result<SocketAddr, BoxError> {
    proxy(upstream, None, |reply| {
        if let Some(at) = reply.windows(3).position(|w| w == [0x42, 1, 2]) {
            reply[at] = 0x47;
        }
    })
    .await
}

async fn proxy(
    upstream: SocketAddr,
    mut first_delay: Option<Duration>,
    patch: fn(&mut [u8]),
) -> Result<SocketAddr, BoxError> {
    let front = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let addr = front.local_addr()?;
    tokio::spawn(async move {
        let mut buf = vec![0u8; 65_535];
        while let Ok((n, peer)) = front.recv_from(&mut buf).await {
            let packet = buf[..n].to_vec();
            let front = Arc::clone(&front);
            let wait = first_delay.take();
            tokio::spawn(async move {
                let back = UdpSocket::bind("127.0.0.1:0").await?;
                back.send_to(&packet, upstream).await?;
                let mut reply = vec![0u8; 65_535];
                let n = back.recv(&mut reply).await?;
                patch(&mut reply[..n]);
                if let Some(wait) = wait {
                    tokio::time::sleep(wait).await;
                }
                front.send_to(&reply[..n], peer).await
            });
        }
    });
    Ok(addr)
}

/// Jalankan `work` sambil mengukur jeda terpanjang detak 5 ms pada runtime ini.
/// Panggil di runtime satu thread: jeda besar berarti ada yang memblokir thread.
pub async fn longest_stall<F: Future>(work: F) -> (F::Output, Duration) {
    let worst = Cell::new(Duration::ZERO);
    let beat = async {
        loop {
            let start = Instant::now();
            tokio::time::sleep(Duration::from_millis(5)).await;
            worst.set(worst.get().max(start.elapsed()));
        }
    };
    let output = tokio::select! {
        output = work => output,
        () = beat => unreachable!("detak tidak pernah selesai"),
    };
    (output, worst.get())
}
