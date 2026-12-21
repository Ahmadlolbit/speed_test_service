package config

import (
	"errors"
	"fmt"
	"log/slog"
)

type Config struct {
	LogLevel slog.Level
	HTTPAddr string
	Username string
	Password string
}

func Load(getenv func(string) string) (Config, error) {
	var errs []error

	cfg := Config{
		LogLevel: lookup(&errs, getenv, "LOG_LEVEL", slog.LevelInfo, level),
		HTTPAddr: lookup(&errs, getenv, "HTTP_ADDR", ":8080", text),
		Username: lookup(&errs, getenv, "BASIC_AUTH_USERNAME", "", text),
		Password: lookup(&errs, getenv, "BASIC_AUTH_PASSWORD", "", text),
	}

	if (cfg.Username == "") != (cfg.Password == "") {
		missing, given := "BASIC_AUTH_USERNAME", "BASIC_AUTH_PASSWORD"
		if cfg.Password == "" {
			missing, given = given, missing
		}
		errs = append(errs, fmt.Errorf("%s: must be set when %s is set", missing, given))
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
