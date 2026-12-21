package features

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net/http"
	"sync"
)

const (
	sdkWorkers       = 20
	sdkWarmUpPings   = 5
	sdkPings         = 12
	sdkChunk         = 6 << 20
	sdkCutRead       = 64 << 10
	sdkFirstUpload   = 4 << 20
	sdkSecondUpload  = 8 << 20
	sdkCutUploadSent = 1 << 20
)

type sdkAnswer struct {
	method       string
	path         string
	askedRange   string
	cut          bool
	status       int
	contentRange string
	read         int64
}

type sdkRun struct {
	service *service
	client  *http.Client
	header  http.Header

	mu      sync.Mutex
	answers []sdkAnswer
	errs    []error
}

func (s *service) sdkRunsAFullTest(version string) error {
	transport := &http.Transport{MaxIdleConnsPerHost: 32}
	defer transport.CloseIdleConnections()

	header := http.Header{}
	header.Set("Cache-Control", "no-store")
	if s.env["BASIC_AUTH_USERNAME"] != "" {
		setBasicAuth(header, s.env["BASIC_AUTH_USERNAME"], s.env["BASIC_AUTH_PASSWORD"])
	}

	run := &sdkRun{
		service: s,
		client:  &http.Client{Transport: transport, Timeout: waitLimit},
		header:  header,
	}
	s.sdkAnswers = nil

	run.call(http.MethodHead, "/health", nil, nil, 0)

	sizes, err := run.files()
	if err != nil {
		return err
	}

	for range sdkWarmUpPings + sdkPings {
		run.call(http.MethodGet, "/health", nil, nil, 0)
	}

	run.call(http.MethodGet, "/download/test-1MB.bin", http.Header{"Range": {"bytes=0-262143"}}, nil, 0)
	run.call(http.MethodGet, "/download/test-5MB.bin", http.Header{"Range": {"bytes=0-4194303"}}, nil, 0)

	files := []string{"test-500MB.bin", "test-1024MB.bin"}
	run.together(func(worker int) {
		name := files[worker%len(files)]
		run.call(http.MethodGet, "/download/"+name, run.rangeOf(sizes[name]), nil, 0)
		run.call(http.MethodGet, "/download/"+name, run.rangeOf(sizes[name]), nil, sdkCutRead)
	})

	firstUpload := randomBytes(sdkFirstUpload)
	secondUpload := randomBytes(sdkSecondUpload)
	run.together(func(int) {
		run.upload(firstUpload)
		if version == "1.1.0" {
			run.cutUpload(sdkSecondUpload, sdkCutUploadSent)
			return
		}
		run.upload(secondUpload)
	})

	s.sdkAnswers = run.answers
	return errors.Join(run.errs...)
}

func (r *sdkRun) together(work func(worker int)) {
	var wg sync.WaitGroup
	for worker := range sdkWorkers {
		wg.Go(func() { work(worker) })
	}
	wg.Wait()
}

func (r *sdkRun) rangeOf(size int64) http.Header {
	start := rand.Int64N(size - sdkChunk)
	return http.Header{"Range": {fmt.Sprintf("bytes=%d-%d", start, start+sdkChunk-1)}}
}

func (r *sdkRun) request(method, path string, extra http.Header, body io.Reader) (*http.Request, error) {
	req, err := http.NewRequest(method, "http://"+r.service.addr+path, body)
	if err != nil {
		return nil, err
	}
	req.Header = r.header.Clone()
	for name, values := range extra {
		req.Header[name] = values
	}
	return req, nil
}

func (r *sdkRun) call(method, path string, extra http.Header, body []byte, cutAfter int64) []byte {
	req, err := r.request(method, path, extra, bytes.NewReader(body))
	if err != nil {
		r.fail(err)
		return nil
	}

	resp, err := r.client.Do(req)
	if err != nil {
		r.fail(fmt.Errorf("%s %s: %w", method, path, err))
		return nil
	}
	defer resp.Body.Close()

	var reader io.Reader = resp.Body
	if cutAfter > 0 {
		reader = io.LimitReader(resp.Body, cutAfter)
	}
	answer, err := io.ReadAll(reader)
	if err != nil {
		r.fail(fmt.Errorf("%s %s: %w", method, path, err))
	}

	r.record(sdkAnswer{
		method:       method,
		path:         path,
		askedRange:   req.Header.Get("Range"),
		cut:          cutAfter > 0,
		status:       resp.StatusCode,
		contentRange: resp.Header.Get("Content-Range"),
		read:         int64(len(answer)),
	})
	return answer
}

func (r *sdkRun) files() (map[string]int64, error) {
	answer := r.call(http.MethodGet, "/api/files", nil, nil, 0)
	files, err := parseFiles(answer)
	if err != nil {
		return nil, err
	}
	if len(files) != 10 {
		return nil, fmt.Errorf("the file list has %d files, want 10: %s", len(files), answer)
	}

	sizes := map[string]int64{}
	for _, file := range files {
		sizes[file.name] = file.size
	}
	return sizes, nil
}

func (r *sdkRun) upload(body []byte) {
	header := http.Header{}
	setTheSDKUploadHeaders(header)
	r.call(http.MethodPost, "/upload", header, body, 0)
}

func (r *sdkRun) cutUpload(size, after int64) {
	req, err := r.request(http.MethodPost, "/upload", nil, &cutBody{left: after})
	if err != nil {
		r.fail(err)
		return
	}
	req.ContentLength = size
	setTheSDKUploadHeaders(req.Header)

	resp, err := r.client.Do(req)
	if err == nil {
		resp.Body.Close()
		r.fail(fmt.Errorf("the upload was not cut: the answer is %d", resp.StatusCode))
	}
}

func (r *sdkRun) record(answer sdkAnswer) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.answers = append(r.answers, answer)
}

func (r *sdkRun) fail(err error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.errs = append(r.errs, err)
}

func (s *service) everyAnswerWasOneTheSDKAccepts() error {
	var errs []error
	for _, answer := range s.sdkAnswers {
		call := fmt.Sprintf("%s %s", answer.method, answer.path)
		switch {
		case answer.status == http.StatusUnauthorized || answer.status == http.StatusForbidden:
			errs = append(errs, fmt.Errorf("%s: the answer is %d", call, answer.status))
		case answer.path == "/health" || answer.path == "/api/files":
			if answer.status < 200 || answer.status > 299 {
				errs = append(errs, fmt.Errorf("%s: the answer is %d, want 2xx", call, answer.status))
			}
		case answer.path == "/upload":
			if answer.status != http.StatusNoContent {
				errs = append(errs, fmt.Errorf("%s: the answer is %d, want %d", call, answer.status, http.StatusNoContent))
			}
		default:
			if answer.status != http.StatusPartialContent {
				errs = append(errs, fmt.Errorf("%s: the answer is %d, want %d", call, answer.status, http.StatusPartialContent))
			}
			if answer.contentRange == "" {
				errs = append(errs, fmt.Errorf("%s: the answer has no Content-Range", call))
			}
			var start, end int64
			fmt.Sscanf(answer.askedRange, "bytes=%d-%d", &start, &end)
			if !answer.cut && answer.read != end-start+1 {
				errs = append(errs, fmt.Errorf("%s: read %d bytes of %s, want %d", call, answer.read, answer.askedRange, end-start+1))
			}
		}
	}
	return errors.Join(errs...)
}
