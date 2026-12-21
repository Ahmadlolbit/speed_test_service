package api

import (
	"net/http"
	"time"
)

func (a *API) download(w http.ResponseWriter, r *http.Request) {
	file, ok := findFile(r.PathValue("fileName"))
	if !ok {
		writeError(w, errUnknownFile)
		return
	}

	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Cache-Control", "no-store")
	http.ServeContent(w, r, "", time.Time{}, newReader(a.block, file.Size))
}
