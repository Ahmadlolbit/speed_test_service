package api

import (
	"bytes"
	"errors"
	"io"
	"testing"
)

func countingBlock(size int) []byte {
	block := make([]byte, size)
	for i := range block {
		block[i] = byte(i)
	}
	return block
}

func TestSeekMovesTheOffsetFromEachOrigin(t *testing.T) {
	tests := []struct {
		name    string
		offset  int64
		whence  int
		want    int64
		wantOff int64
		wantErr bool
	}{
		{name: "from the start", offset: 7, whence: io.SeekStart, want: 7, wantOff: 7},
		{name: "from the current offset", offset: 3, whence: io.SeekCurrent, want: 8, wantOff: 8},
		{name: "from the end gives the size, not the block size", offset: 0, whence: io.SeekEnd, want: 40, wantOff: 40},
		{name: "back from the end", offset: -1, whence: io.SeekEnd, want: 39, wantOff: 39},
		{name: "before the start is an error and keeps the offset", offset: -6, whence: io.SeekCurrent, wantOff: 5, wantErr: true},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			r := newReader(countingBlock(16), 40)
			r.off = 5

			got, err := r.Seek(tt.offset, tt.whence)
			if tt.wantErr && err == nil {
				t.Fatalf("Seek() = %d, want an error", got)
			}
			if !tt.wantErr && (err != nil || got != tt.want) {
				t.Fatalf("Seek() = %d, %v, want %d", got, err, tt.want)
			}
			if r.off != tt.wantOff {
				t.Errorf("the offset is %d, want %d", r.off, tt.wantOff)
			}
		})
	}
}

func TestReadWrapsAroundTheBlock(t *testing.T) {
	block := countingBlock(16)
	r := newReader(block, 40)
	if _, err := r.Seek(10, io.SeekStart); err != nil {
		t.Fatal(err)
	}

	var got []byte
	for len(got) < 12 {
		p := make([]byte, 12-len(got))
		n, err := r.Read(p)
		if err != nil {
			t.Fatalf("Read() error = %v", err)
		}
		if n == 0 {
			t.Fatal("Read() gave no bytes and no error")
		}
		got = append(got, p[:n]...)
	}

	want := []byte{10, 11, 12, 13, 14, 15, 0, 1, 2, 3, 4, 5}
	if !bytes.Equal(got, want) {
		t.Errorf("read %v, want %v", got, want)
	}
}

func TestReadEndsExactlyAtTheSize(t *testing.T) {
	r := newReader(countingBlock(16), 40)
	if _, err := r.Seek(39, io.SeekStart); err != nil {
		t.Fatal(err)
	}

	rest, err := io.ReadAll(r)
	if err != nil || !bytes.Equal(rest, []byte{7}) {
		t.Fatalf("ReadAll() = %v, %v, want [7]", rest, err)
	}

	n, err := r.Read(make([]byte, 8))
	if n != 0 || !errors.Is(err, io.EOF) {
		t.Errorf("Read() at the size = %d, %v, want 0, EOF", n, err)
	}
}
