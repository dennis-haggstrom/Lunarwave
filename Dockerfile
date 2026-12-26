# Lunarwave server image for Unraid (or any Docker host).
# The compiler by its exact checksum: nobody can swap it for another. (The
# Ubuntu base below follows its tag, so it keeps getting security fixes.)
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY server server
COPY core core
# What's new (shown on the web and in the apps) is built into the server.
COPY app/assets/changes.json app/assets/changes.json
RUN cargo build --release -p palantiri-server

# What an update from the web page replaces: the server and the apps for
# phones, TVs and Windows (filled in by CI).
FROM scratch AS release
COPY --from=build /src/target/release/palantiri-server /palantiri-server
COPY apps /apps

FROM ubuntu:24.04
# Jellyfin's ffmpeg build: brings its own current Intel media driver and
# oneVPL runtime, so Quick Sync (av1_qsv) works on Arc cards, plus better
# HDR tone mapping. It lives in /usr/lib/jellyfin-ffmpeg; the links in
# /usr/local/bin come first on PATH.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl gnupg tini hunspell hunspell-en-us hunspell-sv \
    tesseract-ocr tesseract-ocr-eng tesseract-ocr-swe \
 && install -d /etc/apt/keyrings \
 && curl -fsSL https://repo.jellyfin.org/jellyfin_team.gpg.key | gpg --dearmor -o /etc/apt/keyrings/jellyfin.gpg \
 && echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/jellyfin.gpg] https://repo.jellyfin.org/ubuntu noble main" > /etc/apt/sources.list.d/jellyfin.list \
 && apt-get update \
 && apt-get install -y --no-install-recommends jellyfin-ffmpeg7 \
 && ln -s /usr/lib/jellyfin-ffmpeg/ffmpeg /usr/local/bin/ffmpeg \
 && ln -s /usr/lib/jellyfin-ffmpeg/ffprobe /usr/local/bin/ffprobe \
 && ffmpeg -hide_banner -encoders | grep -q av1_qsv \
 && ffmpeg -hide_banner -encoders | grep -q av1_vaapi \
 && ffmpeg -hide_banner -encoders | grep -q libsvtav1 \
 && ffmpeg -hide_banner -encoders | grep -q libopus \
 && apt-get purge -y gnupg && apt-get autoremove -y \
 && rm -rf /var/lib/apt/lists/*
# So `lunarwave-server two-step-off <name>` works in the container's console
# (and by the old name).
RUN ln -s /opt/palantiri/release/palantiri-server /usr/local/bin/lunarwave-server \
 && ln -s /opt/palantiri/release/palantiri-server /usr/local/bin/palantiri-server
# Must stay the last thing that adds files: the update button fetches only
# the image's last layer (server/src/version.rs).
COPY --from=release / /opt/palantiri/release/
# This image's build number and name, for "a new version is ready".
ARG PALANTIRI_IMAGE=""
ARG PALANTIRI_IMAGE_REPO=""
# A fingerprint of everything around the server (this file and the launcher).
# When it changes, the web page asks for a Force update in Unraid instead.
ARG PALANTIRI_BASE=""
ENV PALANTIRI_IMAGE=$PALANTIRI_IMAGE \
    PALANTIRI_IMAGE_REPO=$PALANTIRI_IMAGE_REPO \
    PALANTIRI_BASE=$PALANTIRI_BASE \
    PALANTIRI_DATA=/data \
    PALANTIRI_MOVIES=/media/movies \
    PALANTIRI_LISTEN=0.0.0.0:8420 \
    RUST_LOG=info,sqlx=warn
VOLUME ["/data"]
EXPOSE 8420
# Unraid shows the WebUI button and icon from these, even for a
# container that was not added from the template.
LABEL net.unraid.docker.webui="http://[IP]:[PORT:8420]/" \
      net.unraid.docker.icon="https://raw.githubusercontent.com/dennis-haggstrom/Lunarwave/claude/project-thread-uq2zzs/server/src/icon.png" \
      org.opencontainers.image.title="Lunarwave server" \
      palantiri.image="$PALANTIRI_IMAGE" \
      palantiri.base="$PALANTIRI_BASE"
HEALTHCHECK --interval=60s --timeout=5s CMD ["curl", "-fsS", "-o", "/dev/null", "http://127.0.0.1:8420/api/health"]
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/palantiri/release/palantiri-server", "launch"]
