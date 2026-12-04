package api

import (
	"log/slog"
	"net/http"
)

type API struct {
	logger *slog.Logger
}

func New(logger *slog.Logger) *API {
	return &API{logger: logger}
}

func (a *API) Routes() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /health", a.health)
	mux.HandleFunc("GET /api/files", a.files)
	return mux
}
