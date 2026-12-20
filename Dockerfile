# Palantíri server image for Unraid (or any Docker host).
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY server server
COPY core core
RUN cargo build --release -p palantiri-server

FROM ubuntu:24.04
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates ffmpeg tini \
      intel-media-va-driver-non-free mesa-va-drivers vainfo \
      libmfx-gen1.2 libvpl2 \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/palantiri-server /usr/local/bin/palantiri-server
ENV PALANTIRI_DATA=/data \
    PALANTIRI_MOVIES=/media/movies \
    PALANTIRI_LISTEN=0.0.0.0:8420 \
    RUST_LOG=info,sqlx=warn
VOLUME ["/data"]
EXPOSE 8420
# Unraid shows the WebUI button and icon from these, even for a
# container that was not added from the template.
LABEL net.unraid.docker.webui="http://[IP]:[PORT:8420]/" \
      net.unraid.docker.icon="http://192.168.68.57:8420/icon.png" \
      org.opencontainers.image.title="Palantíri server"
HEALTHCHECK --interval=60s --timeout=5s CMD ["/bin/sh", "-c", "exec 3<>/dev/tcp/127.0.0.1/8420 || exit 1"]
ENTRYPOINT ["/usr/bin/tini", "--", "palantiri-server"]
