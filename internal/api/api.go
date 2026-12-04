package api

import (
	"crypto/rand"
	"log/slog"
	"net/http"
)

type API struct {
	logger *slog.Logger
	block  []byte
}

func New(logger *slog.Logger) *API {
	block := make([]byte, blockSize)
	rand.Read(block)
	return &API{logger: logger, block: block}
}

func (a *API) Routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /health", a.health)
	mux.Handle("GET /api/files", a.record(http.HandlerFunc(a.files)))
	mux.Handle("GET /download/{fileName}", a.record(http.HandlerFunc(a.download)))
	mux.Handle("POST /upload", a.record(http.HandlerFunc(a.upload)))
	return mux
}
