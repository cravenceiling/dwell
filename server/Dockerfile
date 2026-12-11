# Build from the repository root: docker build -f server/Dockerfile -t dwell-server .
FROM rust:1.96.0-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p dwell-server

FROM debian:13.6-slim
COPY --from=build /src/target/release/dwell-server /usr/local/bin/dwell-server
# The server runs as an unprivileged user that owns only its data directory.
RUN useradd --system --uid 10001 --home-dir /data --shell /usr/sbin/nologin dwell \
    && mkdir -p /data \
    && chown dwell:dwell /data \
    && chmod 0700 /data
USER dwell
VOLUME /data
EXPOSE 8787
ENTRYPOINT ["dwell-server", "--listen", "0.0.0.0:8787", "--db", "/data/dwell-server.db"]
