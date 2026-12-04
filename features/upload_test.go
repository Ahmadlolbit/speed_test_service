package features

import (
	"crypto/rand"
	"errors"
	"fmt"
	"net/http"
)

var errCut = errors.New("the client cut the upload")

func randomBytes(size int) []byte {
	body := make([]byte, size)
	rand.Read(body)
	return body
}

func setTheSDKUploadHeaders(header http.Header) {
	header.Set("Content-Type", "application/octet-stream")
	header.Set("X-Speedcheck-Light", "1")
}

func (s *service) uploadArrivesWithRandomBytes(size int, sdkHeaders string) error {
	header := http.Header{}
	if sdkHeaders != "" {
		setTheSDKUploadHeaders(header)
	}
	return s.send(http.MethodPost, "/upload", header, randomBytes(size))
}

type cutBody struct {
	left int64
}

func (b *cutBody) Read(p []byte) (int, error) {
	if b.left == 0 {
		return 0, errCut
	}
	n := min(int64(len(p)), b.left)
	b.left -= n
	return int(n), nil
}

func (s *service) anUploadIsCutByTheClient(size, after int64) error {
	req, err := http.NewRequest(http.MethodPost, "http://"+s.addr+"/upload", &cutBody{left: after})
	if err != nil {
		return err
	}
	req.ContentLength = size
	setTheSDKUploadHeaders(req.Header)

	client := &http.Client{Timeout: waitLimit}
	resp, err := client.Do(req)
	if err == nil {
		resp.Body.Close()
		return fmt.Errorf("the upload was not cut: the answer is %d", resp.StatusCode)
	}
	if !errors.Is(err, errCut) {
		return fmt.Errorf("the upload failed for another reason: %w", err)
	}
	return nil
}
