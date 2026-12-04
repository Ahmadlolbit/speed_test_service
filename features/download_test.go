package features

import (
	"errors"
	"fmt"
	"io"
	"net/http"
	"time"
)

type download struct {
	bytes int64
	err   error
}

func (s *service) aDownloadHasReadItsFirstBytes(byteRange, file string, first int64) error {
	req, err := http.NewRequest(http.MethodGet, "http://"+s.addr+"/download/"+file, nil)
	if err != nil {
		return err
	}
	req.Header.Set("Range", byteRange)

	client := &http.Client{Timeout: waitLimit}
	resp, err := client.Do(req)
	if err != nil {
		return err
	}
	if resp.StatusCode != http.StatusPartialContent {
		resp.Body.Close()
		return fmt.Errorf("the answer is %d, want %d", resp.StatusCode, http.StatusPartialContent)
	}

	read, err := io.CopyN(io.Discard, resp.Body, first)
	if err != nil {
		resp.Body.Close()
		return err
	}

	s.download = make(chan download, 1)
	go func() {
		defer resp.Body.Close()
		rest, err := io.Copy(io.Discard, resp.Body)
		s.download <- download{bytes: read + rest, err: err}
	}()
	return nil
}

func (s *service) theDownloadEndsWithAllBytes(want int64) error {
	select {
	case got := <-s.download:
		if got.err != nil {
			return fmt.Errorf("the download ended after %d bytes: %w", got.bytes, got.err)
		}
		if got.bytes != want {
			return fmt.Errorf("the download ended with %d bytes, want %d", got.bytes, want)
		}
		return nil
	case <-time.After(waitLimit):
		return errors.New("the download did not end")
	}
}
