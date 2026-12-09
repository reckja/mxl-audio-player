# syntax=docker/dockerfile:1
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
RUN cargo build --release

FROM debian:bookworm-slim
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
RUN groupadd -g 1000 player && useradd -u 1000 -g 1000 -M -s /usr/sbin/nologin player \
 && mkdir -p /config /data/library && chown -R 1000:1000 /config /data
COPY --from=build /src/target/release/mxl-audio-player /usr/local/bin/mxl-audio-player
USER 1000:1000
ENTRYPOINT ["/usr/local/bin/mxl-audio-player"]
