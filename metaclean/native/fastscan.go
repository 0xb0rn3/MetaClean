package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"syscall"
)

const version = "1.0.0"

type fileRecord struct {
	Rel string
	Name string
	Size int64
	MTime float64
	MTimeNS int64
	Hash string
	info fs.FileInfo
}
type groupRecord struct {
	Hash string
	Size int64
	Files []fileRecord
	Copies int
	WastedBytes int64
}
type output struct {
	Version string
	Scanned int
	Candidates int
	Hashed int
	Failed int
	Folders int
	SkippedDirs int
	Images []fileRecord
	Groups []groupRecord
}
type hashResult struct { record fileRecord; err error }

var noiseDirs = map[string]bool{
	".thumbnails": true, ".cache": true, "cache": true, "caches": true,
	"tmp": true, "temp": true, "thumbnails": true, "lost+found": true,
	"$recycle.bin": true, "recycle.bin": true,
}
var noiseFiles = map[string]bool{
	".nomedia": true, ".ds_store": true, "thumbs.db": true, "desktop.ini": true,
}
var noiseSuffixes = []string{
	".tmp", ".temp", ".part", ".partial", ".crdownload", ".download",
	".lock", ".swp", ".log", ".bak",
}
var imageExts = map[string]bool{
	".jpg": true, ".jpeg": true, ".jpe": true, ".png": true, ".gif": true,
	".webp": true, ".heic": true, ".heif": true, ".avif": true, ".bmp": true,
	".tif": true, ".tiff": true, ".dng": true, ".cr2": true, ".cr3": true,
	".nef": true, ".arw": true, ".raf": true, ".rw2": true, ".orf": true,
	".pef": true,
}

func isNoise(rel string, isDir bool) bool {
	parts := strings.Split(strings.ToLower(filepath.ToSlash(rel)), "/")
	if len(parts) >= 2 && parts[0] == "android" && (parts[1] == "data" || parts[1] == "obb") { return true }
	base := strings.ToLower(filepath.Base(rel))
	if isDir { return noiseDirs[base] }
	if noiseFiles[base] { return true }
	for _, suffix := range noiseSuffixes { if strings.HasSuffix(base, suffix) { return true } }
	return false
}

func hashFile(ctx context.Context, root, full string, before fs.FileInfo) (fileRecord, error) {
	f, err := os.Open(full)
	if err != nil { return fileRecord{}, err }
	defer f.Close()
	h := sha256.New()
	buf := make([]byte, 1024*1024)
	for {
		select { case <-ctx.Done(): return fileRecord{}, ctx.Err(); default: }
		n, readErr := f.Read(buf)
		if n > 0 { _, _ = h.Write(buf[:n]) }
		if readErr == io.EOF { break }
		if readErr != nil { return fileRecord{}, readErr }
	}
	after, err := os.Stat(full)
	if err != nil { return fileRecord{}, err }
	if before.Size() != after.Size() || !before.ModTime().Equal(after.ModTime()) || !os.SameFile(before, after) {
		return fileRecord{}, fmt.Errorf("file changed while hashing")
	}
	rel, err := filepath.Rel(root, full)
	if err != nil { return fileRecord{}, err }
	return fileRecord{
		Rel: filepath.ToSlash(rel), Name: filepath.Base(full), Size: before.Size(),
		MTime: float64(before.ModTime().UnixNano()) / 1e9,
		MTimeNS: before.ModTime().UnixNano(), Hash: hex.EncodeToString(h.Sum(nil)), info: before,
	}, nil
}

func scan(ctx context.Context, root string, includeHidden bool, visual bool, workers int) (output, error) {
	result := output{Version: version, Images: make([]fileRecord, 0), Groups: make([]groupRecord, 0)}
	sizeCounts := make(map[int64]int)
	err := filepath.WalkDir(root, func(full string, entry fs.DirEntry, walkErr error) error {
		if ctx.Err() != nil { return ctx.Err() }
		if walkErr != nil { result.SkippedDirs++; return nil }
		if full == root { return nil }
		rel, err := filepath.Rel(root, full)
		if err != nil { return nil }
		if entry.IsDir() {
			result.Folders++
			if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, true) { return filepath.SkipDir }
			return nil
		}
		if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, false) { return nil }
		info, err := entry.Info()
		if err != nil || !info.Mode().IsRegular() { return nil }
		rec := fileRecord{
			Rel: filepath.ToSlash(rel), Name: entry.Name(), Size: info.Size(),
			MTime: float64(info.ModTime().UnixNano()) / 1e9,
			MTimeNS: info.ModTime().UnixNano(), info: info,
		}
		result.Scanned++
		if visual && imageExts[strings.ToLower(filepath.Ext(entry.Name()))] { result.Images = append(result.Images, rec) }
		sizeCounts[info.Size()]++
		return nil
	})
	if err != nil { return result, err }

	candidateCount := 0
	for _, count := range sizeCounts { if count > 1 { candidateCount += count } }
	result.Candidates = candidateCount
	if candidateCount == 0 { return result, nil }
	if workers < 1 { workers = 1 }
	if workers > 8 { workers = 8 }
	if workers > runtime.NumCPU() { workers = runtime.NumCPU() }
	if workers < 1 { workers = 1 }

	jobs := make(chan fileRecord, workers*2)
	results := make(chan hashResult, workers*2)
	var wg sync.WaitGroup
	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for rec := range jobs {
				full := filepath.Join(root, filepath.FromSlash(rec.Rel))
				hashed, err := hashFile(ctx, root, full, rec.info)
				results <- hashResult{record: hashed, err: err}
			}
		}()
	}
	go func() {
		defer close(jobs)
		_ = filepath.WalkDir(root, func(full string, entry fs.DirEntry, walkErr error) error {
			if ctx.Err() != nil { return ctx.Err() }
			if walkErr != nil || full == root { return nil }
			rel, err := filepath.Rel(root, full)
			if err != nil { return nil }
			if entry.IsDir() {
				if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, true) { return filepath.SkipDir }
				return nil
			}
			if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, false) { return nil }
			info, err := entry.Info()
			if err != nil || !info.Mode().IsRegular() || sizeCounts[info.Size()] < 2 { return nil }
			rec := fileRecord{Rel: filepath.ToSlash(rel), Name: entry.Name(), Size: info.Size(),
				MTime: float64(info.ModTime().UnixNano()) / 1e9, MTimeNS: info.ModTime().UnixNano(), info: info}
			select { case <-ctx.Done(): return ctx.Err(); case jobs <- rec: }
			return nil
		})
	}()
	go func() { wg.Wait(); close(results) }()


	groups := make(map[string][]fileRecord)
	for item := range results {
		if item.err != nil { if ctx.Err() == nil { result.Failed++ }; continue }
		result.Hashed++
		key := fmt.Sprintf("%d:%s", item.record.Size, item.record.Hash)
		groups[key] = append(groups[key], item.record)
	}
	if ctx.Err() != nil { return result, ctx.Err() }

	for _, files := range groups {
		physical := make([]fileRecord, 0, len(files))
		for _, candidate := range files {
			duplicateInode := false
			for _, existing := range physical {
				if os.SameFile(candidate.info, existing.info) { duplicateInode = true; break }
			}
			if !duplicateInode { physical = append(physical, candidate) }
		}
		if len(physical) < 2 { continue }
		sort.Slice(physical, func(i, j int) bool {
			if physical[i].MTimeNS != physical[j].MTimeNS { return physical[i].MTimeNS > physical[j].MTimeNS }
			return strings.ToLower(physical[i].Rel) < strings.ToLower(physical[j].Rel)
		})
		publicFiles := make([]fileRecord, len(physical))
		for i, rec := range physical { rec.info = nil; publicFiles[i] = rec }
		size := physical[0].Size
		result.Groups = append(result.Groups, groupRecord{
			Hash: physical[0].Hash, Size: size, Files: publicFiles,
			Copies: len(publicFiles), WastedBytes: size * int64(len(publicFiles)-1),
		})
	}
	sort.Slice(result.Groups, func(i, j int) bool {
		if result.Groups[i].WastedBytes != result.Groups[j].WastedBytes { return result.Groups[i].WastedBytes > result.Groups[j].WastedBytes }
		if result.Groups[i].Size != result.Groups[j].Size { return result.Groups[i].Size > result.Groups[j].Size }
		return result.Groups[i].Hash < result.Groups[j].Hash
	})
	for i := range result.Images { result.Images[i].info = nil }
	return result, nil
}

func main() {
	root := flag.String("root", ".", "file root to scan")
	includeHidden := flag.Bool("include-hidden", true, "include hidden files and folders")
	visual := flag.Bool("visual", false, "include image inventory for visual matching")
	workers := flag.Int("workers", 4, "maximum hashing workers (1-8)")
	showVersion := flag.Bool("version", false, "print version")
	flag.Parse()
	if *showVersion { fmt.Println(version); return }
	abs, err := filepath.Abs(*root)
	if err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(2) }
	// Termux shared storage is commonly a symlink; resolve the root so WalkDir descends into it.
	if resolved, resolveErr := filepath.EvalSymlinks(abs); resolveErr == nil { abs = resolved }
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	result, err := scan(ctx, abs, *includeHidden, *visual, *workers)
	if err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) }
	enc := json.NewEncoder(os.Stdout)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(result); err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(1) }
}
