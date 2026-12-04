package api

import (
	"encoding/json"
	"net/http"
)

type apiError struct {
	status  int
	code    string
	message string
}

var (
	errUnauthenticated = apiError{status: http.StatusUnauthorized, code: "unauthenticated", message: "The username or password is missing or wrong."}
	errUnknownFile     = apiError{status: http.StatusNotFound, code: "unknown_file", message: "No test file has this name."}
	errTooLarge        = apiError{status: http.StatusRequestEntityTooLarge, code: "too_large", message: "The body is over 16 MiB."}
)

type errorBody struct {
	Error errorDetail `json:"error"`
}

type errorDetail struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func writeJSON(w http.ResponseWriter, status int, body any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	json.NewEncoder(w).Encode(body)
}

func writeError(w http.ResponseWriter, e apiError) {
	writeJSON(w, e.status, errorBody{Error: errorDetail{Code: e.code, Message: e.message}})
}
