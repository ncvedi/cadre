# cadre control room + orchestrator.
#   docker build -t cadre .
#   docker run --rm -p 7878:7878 -e DATABASE_URL=postgres://... cadre
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release --locked --bin cadre

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git docker.io \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home cadre
COPY --from=build /src/target/release/cadre /usr/local/bin/cadre
USER cadre
WORKDIR /home/cadre
ENV CADRE_DATA_DIR=/home/cadre/data \
    CADRE_BIND=0.0.0.0:7878
EXPOSE 7878
HEALTHCHECK --interval=30s --timeout=5s CMD ["sh", "-c", "exec 3<>/dev/tcp/127.0.0.1/7878"]
ENTRYPOINT ["cadre"]
CMD ["serve"]
