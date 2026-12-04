package api

import (
	"errors"
	"io"
)

const blockSize = 8 << 20

var errNegativePosition = errors.New("the offset is before the start")

type reader struct {
	block []byte
	size  int64
	off   int64
}

func newReader(block []byte, size int64) *reader {
	return &reader{block: block, size: size}
}

func (r *reader) Read(p []byte) (int, error) {
	if r.off >= r.size {
		return 0, io.EOF
	}
	want := min(int64(len(p)), r.size-r.off)
	n := copy(p[:want], r.block[r.off%int64(len(r.block)):])
	r.off += int64(n)
	return n, nil
}

func (r *reader) Seek(offset int64, whence int) (int64, error) {
	var abs int64
	switch whence {
	case io.SeekStart:
		abs = offset
	case io.SeekCurrent:
		abs = r.off + offset
	case io.SeekEnd:
		abs = r.size + offset
	}
	if abs < 0 {
		return 0, errNegativePosition
	}
	r.off = abs
	return abs, nil
}
