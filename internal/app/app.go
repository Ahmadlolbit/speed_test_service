package app

import (
	"context"
	"fmt"
	"io"
	"log/slog"

	"github.com/Ahmadlolbit/speed_test_service/internal/api"
	"github.com/Ahmadlolbit/speed_test_service/internal/config"
	"github.com/Ahmadlolbit/speed_test_service/internal/server"
)

func Run(ctx context.Context, getenv func(string) string, stdout io.Writer) int {
	level := new(slog.LevelVar)
	logger := slog.New(slog.NewJSONHandler(stdout, &slog.HandlerOptions{Level: level}))

	if err := serve(ctx, getenv, logger, level); err != nil {
		logger.Error("exiting", "error", err)
		return 1
	}
	return 0
}

func serve(ctx context.Context, getenv func(string) string, logger *slog.Logger, level *slog.LevelVar) error {
	cfg, err := config.Load(getenv)
	if err != nil {
		return fmt.Errorf("load config: %w", err)
	}
	level.Set(cfg.LogLevel)

	srv := server.New(cfg.HTTPAddr, api.New(cfg.Username, cfg.Password, logger).Routes(), logger)

	logger.Info("starting http server", "addr", cfg.HTTPAddr)
	if err := srv.Run(ctx); err != nil {
		return err
	}
	logger.Info("http server stopped")

	return nil
}
