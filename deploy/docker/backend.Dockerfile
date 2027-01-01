# syntax=docker/dockerfile:1
# Target: api, worker, collector, vpn-gateway.
FROM rust:1.100-alpine AS build
WORKDIR /src
# TLS untuk koneksi keluar ke WAHA; ditautkan statis.
RUN apk add --no-cache openssl-dev openssl-libs-static pkgconf
# Kurangi di server dengan RAM kecil.
ARG CARGO_BUILD_JOBS=2
ENV CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS}
COPY Cargo.toml Cargo.lock ./
COPY migrations migrations
COPY crates crates
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p nms-api -p nms-worker -p nms-collector -p nms-vpn-gateway \
    && mkdir /out \
    && cp target/release/nms-api target/release/nms-worker target/release/nms-collector \
        target/release/nms-vpn-gateway /out/ \
    && strip /out/*

FROM alpine:3.25 AS runtime
RUN apk upgrade --no-cache && adduser -D -H -u 10001 nms
USER 10001

FROM runtime AS api
COPY --from=build /out/nms-api /usr/local/bin/
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=5s --start-period=30s --retries=3 \
    CMD wget -q -O /dev/null http://127.0.0.1:8080/api/v1/health
CMD ["nms-api"]

FROM runtime AS worker
# Klien SSH untuk mematikan dan menyalakan port switch.
USER 0
RUN apk add --no-cache openssh-client-default
USER 10001
COPY --from=build /out/nms-worker /usr/local/bin/
ENV WORKER_HEARTBEAT_FILE=/tmp/worker.alive
# Penjadwal menyentuh berkas ini tiap 5 detik selama database bisa dibaca.
HEALTHCHECK --interval=10s --timeout=5s --start-period=30s --retries=3 \
    CMD find /tmp/worker.alive -mmin -1 | grep -q .
CMD ["nms-worker"]

FROM runtime AS collector
COPY --from=build /out/nms-collector /usr/local/bin/
ENV COLLECTOR_HEARTBEAT_FILE=/tmp/collector.alive
EXPOSE 1162/udp 5514/udp 5514/tcp
HEALTHCHECK --interval=10s --timeout=5s --start-period=30s --retries=3 \
    CMD find /tmp/collector.alive -mmin -1 | grep -q .
CMD ["nms-collector"]

# Root di dalam container, tetapi tanpa hak apa pun selain NET_ADMIN dari Compose.
FROM alpine:3.25 AS vpn-gateway
RUN apk upgrade --no-cache && apk add --no-cache iproute2-minimal nftables wireguard-tools-wg
COPY --from=build /out/nms-vpn-gateway /usr/local/bin/
ENV VPN_HEARTBEAT_FILE=/tmp/vpn.alive
HEALTHCHECK --interval=5s --timeout=5s --start-period=30s --retries=6 \
    CMD find /tmp/vpn.alive -mmin -1 | grep -q .
CMD ["nms-vpn-gateway"]
