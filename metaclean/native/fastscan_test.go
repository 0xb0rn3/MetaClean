package main

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"testing"
)

func writeFixture(t *testing.T, root, name string, data []byte) {
	t.Helper()
	path := filepath.Join(root, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil { t.Fatal(err) }
	if err := os.WriteFile(path, data, 0o600); err != nil { t.Fatal(err) }
}

func TestScanFindsByteIdenticalFilesRegardlessOfName(t *testing.T) {
	root := t.TempDir()
	writeFixture(t, root, "photos/original.bin", []byte("identical payload"))
	writeFixture(t, root, "archive/renamed-copy.dat", []byte("identical payload"))
	writeFixture(t, root, "other/same-size.bin", []byte("different payload"))
	result, err := scan(context.Background(), root, true, false, 2, 5000)
	if err != nil { t.Fatal(err) }
	if result.Scanned != 3 { t.Fatalf("scanned = %d, want 3", result.Scanned) }
	if len(result.Groups) != 1 { t.Fatalf("groups = %d, want 1", len(result.Groups)) }
	if result.Groups[0].Copies != 2 { t.Fatalf("copies = %d, want 2", result.Groups[0].Copies) }
	if result.Groups[0].WastedBytes != int64(len("identical payload")) { t.Fatalf("wasted bytes = %d", result.Groups[0].WastedBytes) }
}

func TestScanExcludesHiddenAndNoiseDirectories(t *testing.T) {
	root := t.TempDir()
	writeFixture(t, root, "visible/a.bin", []byte("same"))
	writeFixture(t, root, "visible/b.bin", []byte("same"))
	writeFixture(t, root, ".hidden/c.bin", []byte("same"))
	writeFixture(t, root, "cache/d.bin", []byte("same"))
	result, err := scan(context.Background(), root, false, false, 2, 5000)
	if err != nil { t.Fatal(err) }
	if result.Scanned != 2 { t.Fatalf("scanned = %d, want 2", result.Scanned) }
	if len(result.Groups) != 1 { t.Fatalf("groups = %d, want 1", len(result.Groups)) }
}

func TestScanReturnsImageInventoryOnlyWhenRequested(t *testing.T) {
	root := t.TempDir()
	writeFixture(t, root, "image.jpg", []byte("not a real jpeg"))
	without, err := scan(context.Background(), root, true, false, 1, 5000)
	if err != nil { t.Fatal(err) }
	with, err := scan(context.Background(), root, true, true, 1, 5000)
	if err != nil { t.Fatal(err) }
	if len(without.Images) != 0 { t.Fatalf("images without visual mode = %d", len(without.Images)) }
	if len(with.Images) != 1 { t.Fatalf("images with visual mode = %d, want 1", len(with.Images)) }
}

func TestVisualClustersDoNotMergeTransitiveChains(t *testing.T) {
	// A is close to B, B is close to C, but C is outside the threshold from A.
	// The algorithm must keep C out of A's representative group.
	values := [][4]uint64{
		{0, 0, 0, 0},
		{(1 << 18) - 1, 0, 0, 0},
		{(1 << 36) - 1, 0, 0, 0},
	}
	valid := make([]visualResult, len(values))
	for i, value := range values {
		valid[i] = visualResult{
			index: i,
			value: value,
			file: visualFile{
				Rel: string(rune('a' + i)) + ".jpg",
				Size: int64(300 - i*50),
				MTimeNS: int64(300 - i*50),
				SHA256: string(rune('A' + i)),
			},
		}
	}
	clusters, _ := visualClusters(valid, 18)
	if len(clusters) != 2 {
		t.Fatalf("cluster count = %d, want 2", len(clusters))
	}
	if got := len(clusters[0]); got != 2 {
		t.Fatalf("representative A group size = %d, want 2", got)
	}
	if got := len(clusters[2]); got != 1 {
		t.Fatalf("C representative group size = %d, want 1", got)
	}
}

func TestVisualFingerprintHammingAndBKTree(t *testing.T) {
    base := [4]uint64{0x1234, 0x5678, 0x9abc, 0xdef0}
    near := base
    near[0] ^= 0b101
    far := base
    far[0] ^= ^uint64(0)
    if got := visualDistance(base, near); got != 2 {
        t.Fatalf("distance = %d, want 2", got)
    }
    tree := &bkNode{value: base, items: []int{7}}
    matches := make([]visualMatch, 0)
    tree.query(near, 3, &matches)
    if len(matches) != 1 || matches[0].index != 7 || matches[0].distance != 2 {
        t.Fatalf("near query = %#v, want one distance-2 match", matches)
    }
    matches = matches[:0]
    tree.query(far, 3, &matches)
    if len(matches) != 0 {
        t.Fatalf("far query = %#v, want no matches", matches)
    }
    tree.add(near, 8)
    matches = matches[:0]
    tree.query(base, 3, &matches)
    if len(matches) != 2 {
        t.Fatalf("query after insert returned %d matches, want 2", len(matches))
    }
}

func TestImageHeapRetainsLargestThenNewestWithinBound(t *testing.T) {
    candidates := imageHeap{}
    all := []fileRecord{
        {Rel: "old-large.jpg", Size: 900, MTimeNS: 10},
        {Rel: "new-small.jpg", Size: 100, MTimeNS: 99},
        {Rel: "mid.jpg", Size: 500, MTimeNS: 50},
        {Rel: "new-large.jpg", Size: 900, MTimeNS: 20},
        {Rel: "same-size-a.jpg", Size: 500, MTimeNS: 40},
    }
    for _, record := range all {
        retainImageCandidate(&candidates, record, 3)
    }
    if len(candidates) != 3 {
        t.Fatalf("retained %d images, want exactly 3", len(candidates))
    }
    sort.Slice(candidates, func(i, j int) bool { return imageBetter(candidates[i], candidates[j]) })
    got := []string{candidates[0].Rel, candidates[1].Rel, candidates[2].Rel}
    want := []string{"new-large.jpg", "old-large.jpg", "mid.jpg"}
    for i := range want {
        if got[i] != want[i] {
            t.Fatalf("rank %d = %q, want %q (all: %#v)", i, got[i], want[i], got)
        }
    }
}

func writePPMFixture(t *testing.T, root, name string, offset byte) {
    t.Helper()
    path := filepath.Join(root, name)
    file, err := os.Create(path)
    if err != nil { t.Fatal(err) }
    if _, err := file.WriteString("P6\\n17 16\\n255\\n"); err != nil {
        file.Close()
        t.Fatal(err)
    }
    pixels := make([]byte, 17*16*3)
    for y := 0; y < 16; y++ {
        for x := 0; x < 17; x++ {
            value := byte(x*9) + offset
            index := (y*17 + x)*3
            pixels[index], pixels[index+1], pixels[index+2] = value, value, value
        }
    }
    if _, err := file.Write(pixels); err != nil {
        file.Close()
        t.Fatal(err)
    }
    if err := file.Close(); err != nil { t.Fatal(err) }
}

func TestNativeVisualScanFindsReencodedStillImages(t *testing.T) {
    ffmpeg, err := exec.LookPath("ffmpeg")
    if err != nil { t.Skip("FFmpeg is not installed in this test environment") }
    _ = ffmpeg
    root := t.TempDir()
    writePPMFixture(t, root, "camera-a.jpg", 0)
    writePPMFixture(t, root, "camera-b.jpg", 1)
    result, err := scan(context.Background(), root, true, true, 2, 20)
    if err != nil { t.Fatal(err) }
    if result.Scanned != 2 { t.Fatalf("scanned = %d, want 2", result.Scanned) }
    if len(result.Groups) != 0 { t.Fatalf("exact groups = %d, want 0", len(result.Groups)) }
    if len(result.VisualGroups) != 1 { t.Fatalf("visual groups = %d, want 1", len(result.VisualGroups)) }
    if result.VisualGroups[0].Copies != 2 { t.Fatalf("visual copies = %d, want 2", result.VisualGroups[0].Copies) }
}
