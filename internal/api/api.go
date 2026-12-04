package api

import (
	"crypto/rand"
	"log/slog"
	"net/http"
)

type API struct {
	username string
	password string
	logger   *slog.Logger
	block    []byte
}

func New(username, password string, logger *slog.Logger) *API {
	block := make([]byte, blockSize)
	rand.Read(block)
	return &API{username: username, password: password, logger: logger, block: block}
}

func (a *API) Routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /health", a.health)
	mux.Handle("GET /api/files", a.record(a.authenticate(http.HandlerFunc(a.files))))
	mux.Handle("GET /download/{fileName}", a.record(a.authenticate(http.HandlerFunc(a.download))))
	mux.Handle("POST /upload", a.record(a.authenticate(http.HandlerFunc(a.upload))))
	return mux
}
