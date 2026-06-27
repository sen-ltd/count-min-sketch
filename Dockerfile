# Build stage — compile a static Alpine binary.
FROM rust:1.85-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /work

COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main() {}" > src/main.rs && \
    cargo build --release --locked && \
    rm -rf src target/release/cms* target/release/deps/cms*

COPY src/ ./src/
RUN cargo build --release --locked && \
    strip target/release/cms

# Runtime stage — alpine + binary, non-root.
FROM alpine:3.20
RUN adduser -D -u 10001 cms
COPY --from=build /work/target/release/cms /usr/local/bin/cms
USER cms
WORKDIR /data
ENTRYPOINT ["cms"]
