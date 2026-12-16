# Build and test image: Debian 13, the system it runs on.
FROM rust:1-trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
    libdvdread-dev ffmpeg dvdauthor mjpegtools genisoimage fonts-dejavu-core python3 && rm -rf /var/lib/apt/lists/* \
    && rustup component add clippy
WORKDIR /src
