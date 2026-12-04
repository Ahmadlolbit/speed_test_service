package api

import (
	"io"
	"net/http"
)

const uploadLimit = 16 << 20

func (a *API) upload(w http.ResponseWriter, r *http.Request) {
	body := http.MaxBytesReader(w, r.Body, uploadLimit)
	if _, err := io.Copy(io.Discard, body); err != nil {
		w.WriteHeader(http.StatusBadRequest)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}
