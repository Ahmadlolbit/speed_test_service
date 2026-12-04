-include .env
export

BINARY := bin/speed_test_service

.PHONY: run build test lint up

run:
	go run .

build:
	CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o $(BINARY) .

test:
	go test -race ./...

lint:
	@unformatted=$$(gofmt -l .); if [ -n "$$unformatted" ]; then echo "$$unformatted"; exit 1; fi
	go vet ./...

up:
	docker compose up -d --build
