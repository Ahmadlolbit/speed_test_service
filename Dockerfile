FROM golang:1.27.3-alpine3.24 AS build
WORKDIR /src

COPY go.mod go.sum ./
RUN go mod download && go mod verify

COPY . .
RUN CGO_ENABLED=0 GOOS=linux \
    go build -trimpath -ldflags="-s -w" -o /out/speed_test_service .

FROM gcr.io/distroless/static-debian13:nonroot

COPY --from=build --chown=nonroot:nonroot /out/speed_test_service /speed_test_service

EXPOSE 8080

ENTRYPOINT ["/speed_test_service"]
