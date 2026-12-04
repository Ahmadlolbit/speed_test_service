package features

import (
	"encoding/json"
	"fmt"
	"strconv"

	"github.com/cucumber/godog"
)

type listedFile struct {
	name  string
	size  int64
	label string
}

func parseFiles(answer []byte) ([]listedFile, error) {
	var list struct {
		Files []map[string]json.RawMessage `json:"files"`
	}
	if err := json.Unmarshal(answer, &list); err != nil {
		return nil, fmt.Errorf("the answer is not a list of files: %w: %s", err, answer)
	}

	files := make([]listedFile, len(list.Files))
	for i, file := range list.Files {
		for _, key := range []string{"name", "size", "label"} {
			if raw, ok := file[key]; !ok || string(raw) == "null" {
				return nil, fmt.Errorf("file %d has no %s: %s", i+1, key, answer)
			}
		}

		if err := json.Unmarshal(file["name"], &files[i].name); err != nil {
			return nil, fmt.Errorf("the name of file %d is not text: %s", i+1, file["name"])
		}
		if err := json.Unmarshal(file["size"], &files[i].size); err != nil {
			return nil, fmt.Errorf("the size of file %d is not a whole number: %s", i+1, file["size"])
		}
		if err := json.Unmarshal(file["label"], &files[i].label); err != nil {
			return nil, fmt.Errorf("the label of file %d is not text: %s", i+1, file["label"])
		}
	}
	return files, nil
}

func (s *service) theFilesAre(table *godog.Table) error {
	files, err := parseFiles(s.answer)
	if err != nil {
		return err
	}

	rows := table.Rows[1:]
	if len(files) != len(rows) {
		return fmt.Errorf("the answer lists %d files, want %d: %s", len(files), len(rows), s.answer)
	}

	for i, row := range rows {
		wantSize, err := strconv.ParseInt(row.Cells[1].Value, 10, 64)
		if err != nil {
			return err
		}
		got := fmt.Sprintf("%s %d %s", files[i].name, files[i].size, files[i].label)
		if want := fmt.Sprintf("%s %d %s", row.Cells[0].Value, wantSize, row.Cells[2].Value); got != want {
			return fmt.Errorf("file %d is %q, want %q", i+1, got, want)
		}
	}
	return nil
}
