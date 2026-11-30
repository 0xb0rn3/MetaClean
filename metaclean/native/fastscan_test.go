package main

import (
	"context"
	"os"
	"path/filepath"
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
