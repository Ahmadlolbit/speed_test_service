package api

import (
	"crypto/subtle"
	"net/http"
)

const realm = "Speed Test"

func (a *API) authenticate(next http.Handler) http.Handler {
	if a.username == "" {
		return next
	}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		username, password, ok := r.BasicAuth()
		usernameMatches := subtle.ConstantTimeCompare([]byte(username), []byte(a.username))
		passwordMatches := subtle.ConstantTimeCompare([]byte(password), []byte(a.password))
		if !ok || usernameMatches&passwordMatches != 1 {
			w.Header().Set("WWW-Authenticate", `Basic realm="`+realm+`"`)
			writeError(w, errUnauthenticated)
			return
		}
		next.ServeHTTP(w, r)
	})
}
