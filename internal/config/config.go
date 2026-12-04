package config

import (
	"errors"
	"fmt"
	"log/slog"
)

type Config struct {
	LogLevel slog.Level
	HTTPAddr string
}

func Load(getenv func(string) string) (Config, error) {
	var errs []error

	cfg := Config{
		LogLevel: lookup(&errs, getenv, "LOG_LEVEL", slog.LevelInfo, level),
		HTTPAddr: lookup(&errs, getenv, "HTTP_ADDR", ":8080", text),
	}

	return cfg, errors.Join(errs...)
}

func lookup[T any](errs *[]error, getenv func(string) string, key string, fallback T, parse func(string) (T, error)) T {
	raw := getenv(key)
	if raw == "" {
		return fallback
	}

	value, err := parse(raw)
	if err != nil {
		*errs = append(*errs, fmt.Errorf("%s: %w", key, err))
		return fallback
	}

	return value
}

func text(raw string) (string, error) {
	return raw, nil
}

func level(raw string) (slog.Level, error) {
	var l slog.Level
	err := l.UnmarshalText([]byte(raw))
	return l, err
}
