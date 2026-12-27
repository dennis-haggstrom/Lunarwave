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

# Speech recognition, for telling a commentary from the film
# (server/src/processing/listen.rs): Whisper base, run by sherpa-onnx on the
# CPU. Both by their exact checksums.
FROM rust:1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS speech
RUN set -eu; mkdir -p /get /speech /try; cd /get; \
    from=https://github.com/k2-fsa/sherpa-onnx/releases/download; \
    curl -fsSL -o run.tbz "$from/v2.0.4/sherpa-onnx-v2.0.4-linux-x64-static-no-tts.tar.bz2"; \
    curl -fsSL -o model.tbz "$from/asr-models/sherpa-onnx-whisper-base.tar.bz2"; \
    echo "93fab6f14d1ea28ef98c01fef8bf16690e73a5067c39c51c3037affaec5390f0  run.tbz" | sha256sum -c; \
    echo "911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de  model.tbz" | sha256sum -c; \
    tar -xjf run.tbz --strip-components=2 -C /speech --wildcards '*/bin/sherpa-onnx-offline'; \
    tar -xjf model.tbz --strip-components=1; \
    mv base-encoder.int8.onnx /speech/encoder.onnx; \
    mv base-decoder.int8.onnx /speech/decoder.onnx; \
    mv base-tokens.txt /speech/tokens.txt; \
    mv test_wavs/0.wav /try/; chmod -R a+rX /speech; rm -rf /get

FROM ubuntu:24.04
# Jellyfin's ffmpeg build: brings its own current Intel media driver and
# oneVPL runtime, so Quick Sync (av1_qsv) works on Arc cards, plus better
# HDR tone mapping. It lives in /usr/lib/jellyfin-ffmpeg; the links in
# /usr/local/bin come first on PATH.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl gnupg tini hunspell hunspell-en-us hunspell-sv \
    tesseract-ocr tesseract-ocr-eng tesseract-ocr-swe mkvtoolnix \
    imagemagick poppler-utils 7zip unar libimage-exiftool-perl comskip \
    libheif-plugin-aomenc libheif-plugin-libde265 \
 && install -d /etc/apt/keyrings \
 && curl -fsSL https://repo.jellyfin.org/jellyfin_team.gpg.key | gpg --dearmor -o /etc/apt/keyrings/jellyfin.gpg \
 && echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/jellyfin.gpg] https://repo.jellyfin.org/ubuntu noble main" > /etc/apt/sources.list.d/jellyfin.list \
 && apt-get update \
 && apt-get install -y --no-install-recommends jellyfin-ffmpeg7 \
 && ln -s /usr/lib/jellyfin-ffmpeg/ffmpeg /usr/local/bin/ffmpeg \
 && ln -s /usr/lib/jellyfin-ffmpeg/ffprobe /usr/local/bin/ffprobe \
 && ffmpeg -hide_banner -encoders | grep -q av1_qsv \
 && ffmpeg -hide_banner -encoders | grep -q av1_vaapi \
 && ffmpeg -hide_banner -encoders | grep -q hevc_qsv \
 && ffmpeg -hide_banner -encoders | grep -q hevc_vaapi \
 && mkvmerge --version \
 && convert -size 32x32 xc:red avif:/tmp/a.avif && convert avif:/tmp/a.avif webp:/tmp/a.webp && rm /tmp/a.* && pdftotext -v && 7z i > /dev/null && unar -v && exiftool -ver \
 && ffmpeg -hide_banner -h bsf=dovi_rpu | grep -q strip \
 && ffmpeg -loglevel error -f lavfi -i testsrc=d=1:r=24 -vf "format=yuv420p10le,setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc,tonemapx=tonemap=bt2390:desat=0:peak=100:t=bt709:m=bt709:p=bt709:format=yuv420p" -f null - \
 && ffmpeg -hide_banner -encoders | grep -q libsvtav1 \
 && ffmpeg -hide_banner -encoders | grep -q libopus \
 && ffmpeg -loglevel error -f lavfi -i testsrc=d=1:r=24 -fps_mode passthrough -c:v libx265 -x265-params log-level=error \
    -stats_enc_pre:v:0 /tmp/pictures.txt -stats_enc_pre_fmt:v:0 "{ptsi} {tbi} {pts}" -f null - \
 && test "$(grep -cE '^[0-9]{1,6} 1/[0-9]+ [0-9]+$' /tmp/pictures.txt)" = 24 \
 && rm /tmp/pictures.txt \
 && apt-get purge -y gnupg && apt-get autoremove -y \
 && rm -rf /var/lib/apt/lists/*
# So `lunarwave-server two-step-off <name>` works in the container's console
# (and by the old name).
RUN ln -s /opt/palantiri/release/palantiri-server /usr/local/bin/lunarwave-server \
 && ln -s /opt/palantiri/release/palantiri-server /usr/local/bin/palantiri-server
COPY --from=speech /speech /opt/lunarwave-speech
# Does it hear what is said in the example?
RUN --mount=type=bind,from=speech,source=/try,target=/try \
    cd /opt/lunarwave-speech && ./sherpa-onnx-offline --whisper-encoder=encoder.onnx --whisper-decoder=decoder.onnx \
      --tokens=tokens.txt --num-threads=2 /try/0.wav | grep -i nightfall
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
