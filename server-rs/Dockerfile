# Uniview signaling server (Rust) - small image for running on a VPS
FROM rust:1-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release

FROM debian:stable-slim
COPY --from=build /src/target/release/uniview-server /usr/local/bin/uniview-server
ENV PORT=8080
# Owners of the IDs; mount a volume here to keep them when the container is replaced
ENV UNIVIEW_DATA=/data/uniview-ids.json
VOLUME /data
EXPOSE 8080
CMD ["uniview-server"]
