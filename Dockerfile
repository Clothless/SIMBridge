FROM rust:1-slim-bullseye AS builder

WORKDIR /usr/src/simbridge
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
COPY .sqlx ./.sqlx

# Install dependencies
RUN apt-get update && apt-get install -y libpq-dev pkg-config libssl-dev libudev-dev

# Use sqlx offline mode
ENV SQLX_OFFLINE=true
RUN cargo build --release

FROM debian:bullseye-slim
WORKDIR /app

RUN apt-get update && apt-get install -y libpq5 ca-certificates libudev1 && rm -rf /var/lib/apt/lists/*

COPY --from=builder /usr/src/simbridge/target/release/simbridge /usr/local/bin/simbridge
COPY config.toml .

EXPOSE 8090

CMD ["simbridge"]
