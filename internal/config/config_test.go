package config

import (
	"log/slog"
	"testing"
)

func getenv(env map[string]string) func(string) string {
	return func(key string) string { return env[key] }
}

func TestLoadReadsEveryKeyAndNamesABadLevel(t *testing.T) {
	tests := []struct {
		name    string
		env     map[string]string
		want    Config
		wantErr string
	}{
		{
			name: "an empty env gives the defaults",
			env:  nil,
			want: Config{LogLevel: slog.LevelInfo, HTTPAddr: ":8080"},
		},
		{
			name: "every key is read",
			env:  map[string]string{"LOG_LEVEL": "debug", "HTTP_ADDR": "127.0.0.1:9000", "BASIC_AUTH_USERNAME": "user", "BASIC_AUTH_PASSWORD": "pass"},
			want: Config{LogLevel: slog.LevelDebug, HTTPAddr: "127.0.0.1:9000", Username: "user", Password: "pass"},
		},
		{
			name:    "a bad level is named",
			env:     map[string]string{"LOG_LEVEL": "loud"},
			want:    Config{LogLevel: slog.LevelInfo, HTTPAddr: ":8080"},
			wantErr: `LOG_LEVEL: slog: level string "loud": unknown name`,
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			cfg, err := Load(getenv(tt.env))
			if tt.wantErr == "" && err != nil {
				t.Fatalf("Load() error = %v", err)
			}
			if tt.wantErr != "" && (err == nil || err.Error() != tt.wantErr) {
				t.Fatalf("Load() error = %v, want %q", err, tt.wantErr)
			}
			if cfg != tt.want {
				t.Errorf("Load() = %+v, want %+v", cfg, tt.want)
			}
		})
	}
}
