package features

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"sync"
	"testing"
	"time"

	"github.com/cucumber/godog"

	"github.com/Ahmadlolbit/speed_test_service/internal/app"
)

const waitLimit = 30 * time.Second

func TestFeatures(t *testing.T) {
	suite := godog.TestSuite{
		ScenarioInitializer: initializeScenario,
		Options: &godog.Options{
			Format:   "pretty",
			Paths:    []string{"."},
			Strict:   true,
			TestingT: t,
		},
	}

	if suite.Run() != 0 {
		t.Fatal("acceptance tests failed")
	}
}

func initializeScenario(sc *godog.ScenarioContext) {
	s := &service{}

	sc.Before(func(ctx context.Context, _ *godog.Scenario) (context.Context, error) {
		addr, err := freeAddr()
		if err != nil {
			return ctx, err
		}
		s.addr = addr
		s.env = map[string]string{"HTTP_ADDR": addr}
		return ctx, nil
	})
	sc.After(func(ctx context.Context, _ *godog.Scenario, err error) (context.Context, error) {
		return ctx, s.stop()
	})

	sc.Step(`^the service runs$`, s.runs)
	sc.Step(`^(GET|HEAD|POST) (\S+) arrives$`, s.arrives)
	sc.Step(`^the answer is (\d+)$`, s.theAnswerIs)
	sc.Step(`^the header (\S+) is "([^"]*)"$`, s.theHeaderIs)
	sc.Step(`^the body is "([^"]*)"$`, s.theBodyIs)
	sc.Step(`^the body is empty$`, s.theBodyIsEmpty)
}

type service struct {
	env    map[string]string
	addr   string
	cancel context.CancelFunc
	done   chan struct{}
	code   int
	log    syncBuffer
	status int
	answer []byte

	answerHeader http.Header
}

func (s *service) start() error {
	env := s.env
	ctx, cancel := context.WithCancel(context.Background())
	s.cancel = cancel
	s.done = make(chan struct{})

	go func() {
		defer close(s.done)
		s.code = app.Run(ctx, func(key string) string { return env[key] }, &s.log)
	}()

	return nil
}

func (s *service) runs() error {
	if err := s.start(); err != nil {
		return err
	}

	deadline := time.After(waitLimit)
	ticker := time.NewTicker(10 * time.Millisecond)
	defer ticker.Stop()

	for {
		select {
		case <-s.done:
			return fmt.Errorf("the service stopped with code %d: %s", s.code, s.log.String())
		case <-deadline:
			return errors.New("the service did not start")
		case <-ticker.C:
			if s.serving() {
				return nil
			}
		}
	}
}

func (s *service) arrives(method, path string) error {
	req, err := http.NewRequest(method, "http://"+s.addr+path, nil)
	if err != nil {
		return err
	}

	client := &http.Client{Timeout: waitLimit}
	resp, err := client.Do(req)
	if err != nil {
		return err
	}
	defer resp.Body.Close()

	answer, err := io.ReadAll(resp.Body)
	if err != nil {
		return err
	}

	s.status = resp.StatusCode
	s.answer = answer
	s.answerHeader = resp.Header
	return nil
}

func (s *service) theAnswerIs(status int) error {
	if s.status != status {
		return fmt.Errorf("the answer is %d, want %d", s.status, status)
	}
	return nil
}

func (s *service) theHeaderIs(name, value string) error {
	if got := s.answerHeader.Get(name); got != value {
		return fmt.Errorf("the header %s is %q, want %q", name, got, value)
	}
	return nil
}

func (s *service) theBodyIs(body string) error {
	if string(s.answer) != body {
		return fmt.Errorf("the body is %q, want %q", s.answer, body)
	}
	return nil
}

func (s *service) theBodyIsEmpty() error {
	if len(s.answer) != 0 {
		return fmt.Errorf("the body is %q, want it empty", s.answer)
	}
	return nil
}

func (s *service) serving() bool {
	conn, err := net.DialTimeout("tcp", s.addr, 100*time.Millisecond)
	if err != nil {
		return false
	}
	conn.Close()
	return true
}

func (s *service) stop() error {
	if s.done == nil {
		return nil
	}
	s.cancel()

	select {
	case <-s.done:
		return nil
	case <-time.After(waitLimit):
		return errors.New("the service did not shut down")
	}
}

func freeAddr() (string, error) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return "", err
	}
	defer listener.Close()
	return listener.Addr().String(), nil
}

type syncBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *syncBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *syncBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}
