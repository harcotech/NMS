# syntax=docker/dockerfile:1
FROM node:24-alpine AS build
WORKDIR /src
COPY frontend/package.json frontend/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund
COPY frontend ./
RUN npm run build

# Image resmi, karena perbaikan keamanannya terbit paling cepat. Varian slim tanpa curl dan pustaka gambar.
FROM nginx:1.30-alpine-slim
# Berjalan sebagai uid 101: port di atas 1024, dan berkas sementara di /tmp (lihat nms.conf).
RUN apk upgrade --no-cache \
    && sed -i -e '/^user /d' -e 's#^pid .*#pid /tmp/nginx.pid;#' /etc/nginx/nginx.conf \
    && grep -q '^pid /tmp/nginx.pid;' /etc/nginx/nginx.conf
USER 101
COPY deploy/nginx/nms.conf /etc/nginx/conf.d/default.conf
COPY --from=build /src/dist /usr/share/nginx/html
EXPOSE 8080 8443
HEALTHCHECK --interval=10s --timeout=5s --start-period=10s --retries=3 \
    CMD wget -q -O /dev/null http://127.0.0.1:8080/nginx-health
