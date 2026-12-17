# syntax=docker/dockerfile:1
# MXL pin: dmf-mxl/mxl release/v1.1 218ddaa0a08c12ffe75fc475ae65aa3d9eef16d7, fabrics off.

FROM ubuntu:24.04 AS mxl
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        build-essential cmake ninja-build git curl ca-certificates zip unzip tar pkg-config uuid-dev python3 \
    && rm -rf /var/lib/apt/lists/*
COPY scripts/build-mxl.sh /usr/local/bin/build-mxl.sh
RUN VCPKG_ROOT=/opt/vcpkg MXL_BUILD_DIR=/tmp/mxl /usr/local/bin/build-mxl.sh /opt/mxl \
    && rm -rf /tmp/mxl /opt/vcpkg/buildtrees /opt/vcpkg/downloads

FROM ubuntu:24.04 AS mediamtx
ARG TARGETARCH=amd64
ARG MEDIAMTX_VERSION=v1.20.1
ARG MEDIAMTX_SHA256_AMD64=81b143f55a5d23d4a8c028d52869c14ea4a59919900528698fcc97a747fd69c6
ARG MEDIAMTX_SHA256_ARM64=d1689f0bfefb1864e5ed3dcc8495eb2d7ec0a654f90bf3cd48980cb3bd08718a
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
RUN set -eu; \
    case "$TARGETARCH" in amd64) sum=$MEDIAMTX_SHA256_AMD64 ;; arm64) sum=$MEDIAMTX_SHA256_ARM64 ;; *) exit 1 ;; esac; \
    curl -fsSL -o /tmp/m.tgz "https://github.com/bluenviron/mediamtx/releases/download/${MEDIAMTX_VERSION}/mediamtx_${MEDIAMTX_VERSION}_linux_${TARGETARCH}.tar.gz"; \
    echo "$sum  /tmp/m.tgz" | sha256sum -c; \
    mkdir /opt/mediamtx && tar xzf /tmp/m.tgz -C /opt/mediamtx mediamtx LICENSE && rm /tmp/m.tgz

FROM ubuntu:24.04 AS build
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        build-essential cmake curl ca-certificates git pkg-config clang libclang-dev \
    && rm -rf /var/lib/apt/lists/*
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.97.0
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY web ./web
COPY docs ./docs
RUN cargo build --release --locked --bins \
    && install -m 0755 target/release/mxl-audio-player /usr/local/bin/ \
    && install -D -m 0644 "$(ls -d /opt/cargo/registry/src/*/opusic-sys-*/opus | head -1)/COPYING" \
        /usr/local/share/doc/libopus/COPYING

FROM ubuntu:24.04 AS runtime
ARG VERSION=0.0.1
ARG REVISION=unknown
ARG MXL_REVISION=218ddaa0a08c12ffe75fc475ae65aa3d9eef16d7
LABEL org.opencontainers.image.title="mxl-audio-player" \
      org.opencontainers.image.description="Multi-track audio player for the MXL platform" \
      org.opencontainers.image.source="https://github.com/reckja/mxl-audio-player" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${VERSION}" \
      org.opencontainers.image.revision="${REVISION}" \
      io.dmf.mxl.revision="${MXL_REVISION}"
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates libstdc++6 libcap2-bin \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /config /data/library && chown -R 1000:1000 /config /data
COPY --from=mxl /opt/mxl/lib/libmxl.so* /usr/local/lib/
COPY --from=build /usr/local/bin/mxl-audio-player /usr/local/bin/
COPY --from=mediamtx /opt/mediamtx/mediamtx /usr/local/bin/mediamtx
COPY --from=mediamtx /opt/mediamtx/LICENSE /usr/share/doc/mediamtx/LICENSE
COPY --from=build /usr/local/share/doc/libopus/COPYING /usr/share/doc/libopus/COPYING
# CAP_SYS_NICE as a permitted file capability only (+p): with SYS_NICE granted by
# Kubernetes the player raises it for SCHED_FIFO as uid 1000; without it the
# binary still starts (SCHED_OTHER). See V12.
RUN ldconfig && ldd /usr/local/lib/libmxl.so.1 | (! grep -q "not found") \
    && ldd /usr/local/bin/mxl-audio-player | (! grep -q "not found") \
    && setcap cap_sys_nice+p /usr/local/bin/mxl-audio-player
# Runs as uid/gid 1000 with a read-only root file system. Writable: /config (STATE_DIR,
# also the built-in MediaMTX configuration), /data (LIBRARY_DIR, uploads), the MXL
# root and /tmp, all mounted by the deployment.
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/mxl-audio-player"]
