FROM rust:1.100.1-alpine3.24 AS build
WORKDIR /src

RUN apk add --no-cache musl-dev

COPY rust-toolchain.toml ./
RUN rustup toolchain install --no-self-update

COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,sharing=locked \
    find Cargo.toml Cargo.lock rust-toolchain.toml src migrations -exec touch {} + \
    && cargo build --release --locked --config profile.release.strip=true \
    && cp target/release/speed_test_service /speed_test_service

FROM gcr.io/distroless/static-debian13:nonroot

COPY --from=build --chmod=0555 /speed_test_service /speed_test_service

EXPOSE 8080

HEALTHCHECK --interval=10s --timeout=3s --start-period=5s --retries=3 \
    CMD ["/speed_test_service", "healthcheck"]

ENTRYPOINT ["/speed_test_service"]
