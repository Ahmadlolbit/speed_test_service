-include .env
export

.PHONY: run build test lint up

run:
	cargo run

build:
	cargo build --release --locked

test:
	cargo test

lint:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings

up:
	docker compose up -d --build
