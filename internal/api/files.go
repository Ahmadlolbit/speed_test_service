package api

import "net/http"

type testFile struct {
	Name  string `json:"name"`
	Size  int64  `json:"size"`
	Label string `json:"label"`
}

var testFiles = []testFile{
	{Name: "test-1MB.bin", Size: 1048576, Label: "1 MB"},
	{Name: "test-5MB.bin", Size: 5242880, Label: "5 MB"},
	{Name: "test-10MB.bin", Size: 10485760, Label: "10 MB"},
	{Name: "test-25MB.bin", Size: 26214400, Label: "25 MB"},
	{Name: "test-50MB.bin", Size: 52428800, Label: "50 MB"},
	{Name: "test-100MB.bin", Size: 104857600, Label: "100 MB"},
	{Name: "test-200MB.bin", Size: 209715200, Label: "200 MB"},
	{Name: "test-300MB.bin", Size: 314572800, Label: "300 MB"},
	{Name: "test-500MB.bin", Size: 524288000, Label: "500 MB"},
	{Name: "test-1024MB.bin", Size: 1073741824, Label: "1024 MB"},
}

func findFile(name string) (testFile, bool) {
	for _, file := range testFiles {
		if file.Name == name {
			return file, true
		}
	}
	return testFile{}, false
}

func (a *API) files(w http.ResponseWriter, _ *http.Request) {
	writeJSON(w, http.StatusOK, struct {
		Files []testFile `json:"files"`
	}{testFiles})
}
