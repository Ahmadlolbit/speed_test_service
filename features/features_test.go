package features

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/cucumber/godog"

	"github.com/Ahmadlolbit/speed_test_service/internal/app"
)

const (
	waitLimit = 30 * time.Second
	soonLimit = 5 * time.Second
)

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
	sc.Step(`^(GET|POST) (\S+) arrives as the SDK sends it(?: without credentials)?$`, s.arrivesAsTheSDKSendsIt)
	sc.Step(`^the answer is (\d+)$`, s.theAnswerIs)
	sc.Step(`^the header (\S+) is "(.*)"$`, s.theHeaderIs)
	sc.Step(`^the body is "([^"]*)"$`, s.theBodyIs)
	sc.Step(`^the body is empty$`, s.theBodyIsEmpty)
	sc.Step(`^the files are:$`, s.theFilesAre)
	sc.Step(`^the log has (\d+) call lines?$`, s.theLogHasCallLines)
	sc.Step(`^the log has (\d+) call lines? for (GET|HEAD|POST) (\S+) with status (\d+)$`, s.theLogHasCallLinesFor)
	sc.Step(`^(GET|HEAD|POST) (\S+) arrives with the range "([^"]*)"$`, s.arrivesWithTheRange)
	sc.Step(`^the answer has no header (\S+)$`, s.theAnswerHasNoHeader)
	sc.Step(`^the body has (\d+) bytes$`, s.theBodyHasBytes)
	sc.Step(`^the error code is "([^"]*)"$`, s.theErrorCodeIs)
	sc.Step(`^it is told to stop$`, s.stop)
	sc.Step(`^it ends with exit code (\d+)$`, s.endsWithExitCode)
	sc.Step(`^the log says "([^"]*)"$`, s.theLogSays)
	sc.Step(`^a download of the range "([^"]*)" of (\S+) has read its first (\d+) bytes$`, s.aDownloadHasReadItsFirstBytes)
	sc.Step(`^the download ends with all (\d+) bytes$`, s.theDownloadEndsWithAllBytes)
	sc.Step(`^POST /upload arrives with (\d+) random bytes( and the SDK's headers)?$`, s.uploadArrivesWithRandomBytes)
	sc.Step(`^an upload of (\d+) bytes is cut by the client after (\d+) bytes$`, s.anUploadIsCutByTheClient)
	sc.Step(`^the log has no line at level ERROR$`, s.theLogHasNoLineAtLevelError)
	sc.Step(`^the service runs with the username "([^"]*)" and the password "([^"]*)"$`, s.runsWithTheCredentials)
	sc.Step(`^(\w+) is set to "([^"]*)"$`, s.isSetTo)
	sc.Step(`^the service starts$`, s.start)
	sc.Step(`^it stops and names every bad value$`, s.stopsAndNamesEveryBadValue)
	sc.Step(`^(GET|HEAD|POST) (\S+) arrives with the username "([^"]*)" and the password "([^"]*)"$`, s.arrivesWithTheCredentials)
	sc.Step(`^(GET|POST) (\S+) arrives as the SDK sends it with the username "([^"]*)" and the password "([^"]*)"$`, s.arrivesAsTheSDKSendsItWithTheCredentials)
	sc.Step(`^SDK (1\.0\.3|1\.1\.0) runs a full test$`, s.sdkRunsAFullTest)
	sc.Step(`^every answer was one the SDK accepts$`, s.everyAnswerWasOneTheSDKAccepts)
}

type service struct {
	env     map[string]string
	badKeys []string
	addr    string
	cancel  context.CancelFunc
	done    chan struct{}
	code    int
	log     syncBuffer
	status  int
	answer  []byte

	answerHeader http.Header
	download     chan download
	sdkAnswers   []sdkAnswer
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

func (s *service) runsWithTheCredentials(username, password string) error {
	s.env["BASIC_AUTH_USERNAME"] = username
	s.env["BASIC_AUTH_PASSWORD"] = password
	return s.runs()
}

func (s *service) isSetTo(key, value string) error {
	s.env[key] = value
	s.badKeys = append(s.badKeys, key)
	return nil
}

func (s *service) stopsAndNamesEveryBadValue() error {
	if err := s.waitForExit(); err != nil {
		return err
	}
	if s.code == 0 {
		return errors.New("the service exited with code 0, want a non-zero code")
	}

	var exiting []string
	for line := range strings.SplitSeq(s.log.String(), "\n") {
		if strings.Contains(line, `"msg":"exiting"`) {
			exiting = append(exiting, line)
		}
	}
	if len(exiting) != 1 {
		return fmt.Errorf("the log has %d exiting lines, want 1: %s", len(exiting), s.log.String())
	}
	for _, key := range s.badKeys {
		if !strings.Contains(exiting[0], key) {
			return fmt.Errorf("the exiting line does not name %s: %s", key, exiting[0])
		}
	}
	return nil
}

func (s *service) waitForExit() error {
	deadline := time.After(waitLimit)
	ticker := time.NewTicker(10 * time.Millisecond)
	defer ticker.Stop()

	for {
		select {
		case <-s.done:
			return nil
		case <-deadline:
			return errors.New("the service did not stop")
		case <-ticker.C:
			if s.serving() {
				return fmt.Errorf("the service started and serves on %s", s.addr)
			}
		}
	}
}

func (s *service) arrives(method, path string) error {
	return s.send(method, path, http.Header{}, nil)
}

func (s *service) arrivesWithTheCredentials(method, path, username, password string) error {
	header := http.Header{}
	setBasicAuth(header, username, password)
	return s.send(method, path, header, nil)
}

func (s *service) arrivesAsTheSDKSendsIt(method, path string) error {
	return s.sendAsTheSDK(method, path, http.Header{})
}

func (s *service) arrivesAsTheSDKSendsItWithTheCredentials(method, path, username, password string) error {
	header := http.Header{}
	setBasicAuth(header, username, password)
	return s.sendAsTheSDK(method, path, header)
}

func setBasicAuth(header http.Header, username, password string) {
	(&http.Request{Header: header}).SetBasicAuth(username, password)
}

func (s *service) sendAsTheSDK(method, path string, header http.Header) error {
	header.Set("Cache-Control", "no-store")
	if strings.HasPrefix(path, "/download/") {
		header.Set("Range", "bytes=0-65535")
	}
	var body []byte
	if path == "/upload" {
		setTheSDKUploadHeaders(header)
		body = randomBytes(65536)
	}
	return s.send(method, path, header, body)
}

func (s *service) arrivesWithTheRange(method, path, byteRange string) error {
	header := http.Header{}
	header.Set("Range", byteRange)
	return s.send(method, path, header, nil)
}

func (s *service) send(method, path string, header http.Header, body []byte) error {
	req, err := http.NewRequest(method, "http://"+s.addr+path, bytes.NewReader(body))
	if err != nil {
		return err
	}
	req.Header = header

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

func (s *service) endsWithExitCode(code int) error {
	if s.code != code {
		return fmt.Errorf("the service ended with code %d, want %d: %s", s.code, code, s.log.String())
	}
	return nil
}

func (s *service) theLogSays(text string) error {
	if !strings.Contains(s.log.String(), text) {
		return fmt.Errorf("the log does not say %q: %s", text, s.log.String())
	}
	return nil
}

func (s *service) theAnswerHasNoHeader(name string) error {
	if values := s.answerHeader.Values(name); len(values) != 0 {
		return fmt.Errorf("the header %s is %q, want none", name, values)
	}
	return nil
}

func (s *service) theBodyHasBytes(want int) error {
	if len(s.answer) != want {
		return fmt.Errorf("the body has %d bytes, want %d", len(s.answer), want)
	}
	return nil
}

func (s *service) theErrorCodeIs(code string) error {
	var answer struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
	}
	if err := json.Unmarshal(s.answer, &answer); err != nil {
		return fmt.Errorf("the answer is not an error body: %s", s.answer)
	}
	if answer.Error.Code != code {
		return fmt.Errorf("the error code is %q, want %q: %s", answer.Error.Code, code, s.answer)
	}
	return nil
}

func (s *service) theLogHasCallLines(want int) error {
	if got := len(s.callLines()); got != want {
		return fmt.Errorf("the log has %d call lines, want %d: %s", got, want, s.log.String())
	}
	return nil
}

func (s *service) theLogHasCallLinesFor(want int, method, path string, status int) error {
	deadline := time.Now().Add(soonLimit)
	for {
		got := s.callLinesFor(method, path, status)
		if got == want {
			return nil
		}
		if time.Now().After(deadline) {
			return fmt.Errorf("the log has %d call lines for %s %s with status %d, want %d: %s", got, method, path, status, want, s.log.String())
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func (s *service) theLogHasNoLineAtLevelError() error {
	for line := range strings.SplitSeq(s.log.String(), "\n") {
		if strings.Contains(line, `"level":"ERROR"`) {
			return fmt.Errorf("the log has a line at level ERROR: %s", line)
		}
	}
	return nil
}

func (s *service) callLinesFor(method, path string, status int) int {
	count := 0
	for _, line := range s.callLines() {
		if line["method"] == method && line["path"] == path && line["status"] == float64(status) {
			count++
		}
	}
	return count
}

func (s *service) callLines() []map[string]any {
	var lines []map[string]any
	for line := range strings.SplitSeq(s.log.String(), "\n") {
		var entry map[string]any
		if json.Unmarshal([]byte(line), &entry) == nil && entry["msg"] == "call" {
			lines = append(lines, entry)
		}
	}
	return lines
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
