package main

import (
	"context"
	"os"
	"os/signal"
	"syscall"

	"github.com/Ahmadlolbit/speed_test_service/internal/app"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	code := app.Run(ctx, os.Getenv, os.Stdout)
	stop()
	os.Exit(code)
}
