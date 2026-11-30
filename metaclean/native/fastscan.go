package main

import (
	"container/heap"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"io/fs"
	"math/bits"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"sync"
	"syscall"
)

const version = "2.0.0"

type fileRecord struct {
	Rel     string
	Name    string
	Size    int64
	MTime   float64
	MTimeNS int64
	Hash    string
	info    fs.FileInfo
}
type groupRecord struct {
	Hash        string
	Size        int64
	Files       []fileRecord
	Copies      int
	WastedBytes int64
}
type output struct {
	Version       string
	Scanned       int
	Candidates    int
	Hashed        int
	Failed        int
	Folders       int
	SkippedDirs   int
	Images        []fileRecord `json:"-"`
	ImageCount    int          `json:"-"`
	Groups        []groupRecord
	VisualGroups  []visualGroup
	VisualDone    int
	VisualSkipped int
	VisualNote    string
}
type hashResult struct {
	record fileRecord
	err    error
}

type imageHeap []fileRecord

func (h imageHeap) Len() int { return len(h) }

// The least desirable retained image is at the root for O(log n) top-K updates.
func (h imageHeap) Less(i, j int) bool      { return imageBetter(h[j], h[i]) }
func (h imageHeap) Swap(i, j int)           { h[i], h[j] = h[j], h[i] }
func (h *imageHeap) Push(value interface{}) { *h = append(*h, value.(fileRecord)) }
func (h *imageHeap) Pop() interface{} {
	old := *h
	last := len(old) - 1
	value := old[last]
	old[last] = fileRecord{}
	*h = old[:last]
	return value
}
func imageBetter(a, b fileRecord) bool {
	if a.Size != b.Size {
		return a.Size > b.Size
	}
	if a.MTimeNS != b.MTimeNS {
		return a.MTimeNS > b.MTimeNS
	}
	return strings.ToLower(a.Rel) < strings.ToLower(b.Rel)
}
func retainImageCandidate(h *imageHeap, record fileRecord, limit int) {
	if limit < 1 {
		return
	}
	if h.Len() < limit {
		heap.Push(h, record)
		return
	}
	if h.Len() > 0 && imageBetter(record, (*h)[0]) {
		heap.Pop(h)
		heap.Push(h, record)
	}
}

type visualFile struct {
	Rel         string
	Name        string
	Size        int64
	MTime       float64
	MTimeNS     int64
	SHA256      string
	Fingerprint string
}
type visualGroup struct {
	Hash        string
	Size        int64
	Files       []visualFile
	Copies      int
	WastedBytes int64
	Similarity  int
}
type visualWork struct {
	index  int
	record fileRecord
}
type visualResult struct {
	index int
	file  visualFile
	value [4]uint64
	err   error
}
type visualMatch struct {
	index    int
	distance int
}

type bkNode struct {
	value    [4]uint64
	items    []int
	children map[int]*bkNode
}

func visualDistance(a, b [4]uint64) int {
	return bits.OnesCount64(a[0]^b[0]) + bits.OnesCount64(a[1]^b[1]) +
		bits.OnesCount64(a[2]^b[2]) + bits.OnesCount64(a[3]^b[3])
}
func (n *bkNode) add(value [4]uint64, index int) {
	if n == nil {
		return
	}
	current := n
	for {
		d := visualDistance(value, current.value)
		if d == 0 {
			current.items = append(current.items, index)
			return
		}
		if current.children == nil {
			current.children = make(map[int]*bkNode)
		}
		child := current.children[d]
		if child == nil {
			current.children[d] = &bkNode{value: value, items: []int{index}}
			return
		}
		current = child
	}
}
func (n *bkNode) query(value [4]uint64, radius int, found *[]visualMatch) {
	if n == nil {
		return
	}
	stack := []*bkNode{n}
	for len(stack) > 0 {
		last := len(stack) - 1
		current := stack[last]
		stack = stack[:last]
		d := visualDistance(value, current.value)
		if d <= radius {
			for _, index := range current.items {
				*found = append(*found, visualMatch{index: index, distance: d})
			}
		}
		low, high := d-radius, d+radius
		for edge, child := range current.children {
			if edge >= low && edge <= high {
				stack = append(stack, child)
			}
		}
	}
}

// visualClusters uses representative-anchored groups. It deliberately avoids
// transitive A~B~C merging: each additional file must match the group's keeper.
func visualClusters(valid []visualResult, radius int) (map[int][]int, map[int]int) {
	clusters := make(map[int][]int)
	distances := make(map[int]int)
	var tree *bkNode
	for i, item := range valid {
		matches := make([]visualMatch, 0, 4)
		if tree != nil {
			tree.query(item.value, radius, &matches)
		}
		best := visualMatch{index: -1, distance: radius + 1}
		for _, match := range matches {
			if valid[match.index].file.SHA256 == item.file.SHA256 {
				continue
			}
			if match.distance < best.distance ||
				(match.distance == best.distance && match.index < best.index) {
				best = match
			}
		}
		if best.index < 0 {
			clusters[i] = []int{i}
			distances[i] = 0
			if tree == nil {
				tree = &bkNode{value: item.value, items: []int{i}}
			} else {
				tree.add(item.value, i)
			}
			continue
		}
		clusters[best.index] = append(clusters[best.index], i)
		if best.distance > distances[best.index] {
			distances[best.index] = best.distance
		}
	}
	return clusters, distances
}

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
	if len(parts) >= 2 && parts[0] == "android" && (parts[1] == "data" || parts[1] == "obb") {
		return true
	}
	base := strings.ToLower(filepath.Base(rel))
	if isDir {
		return noiseDirs[base]
	}
	if noiseFiles[base] {
		return true
	}
	for _, suffix := range noiseSuffixes {
		if strings.HasSuffix(base, suffix) {
			return true
		}
	}
	return false
}

func hashFile(ctx context.Context, root, full string, before fs.FileInfo) (fileRecord, error) {
	f, err := os.Open(full)
	if err != nil {
		return fileRecord{}, err
	}
	defer f.Close()
	h := sha256.New()
	buf := make([]byte, 1024*1024)
	for {
		select {
		case <-ctx.Done():
			return fileRecord{}, ctx.Err()
		default:
		}
		n, readErr := f.Read(buf)
		if n > 0 {
			_, _ = h.Write(buf[:n])
		}
		if readErr == io.EOF {
			break
		}
		if readErr != nil {
			return fileRecord{}, readErr
		}
	}
	after, err := os.Stat(full)
	if err != nil {
		return fileRecord{}, err
	}
	if before.Size() != after.Size() || !before.ModTime().Equal(after.ModTime()) || !os.SameFile(before, after) {
		return fileRecord{}, fmt.Errorf("file changed while hashing")
	}
	rel, err := filepath.Rel(root, full)
	if err != nil {
		return fileRecord{}, err
	}
	return fileRecord{
		Rel: filepath.ToSlash(rel), Name: filepath.Base(full), Size: before.Size(),
		MTime:   float64(before.ModTime().UnixNano()) / 1e9,
		MTimeNS: before.ModTime().UnixNano(), Hash: hex.EncodeToString(h.Sum(nil)), info: before,
	}, nil
}

func scan(ctx context.Context, root string, includeHidden bool, visual bool, workers int, visualLimit int) (output, error) {
	result := output{Version: version, Images: make([]fileRecord, 0), Groups: make([]groupRecord, 0), VisualGroups: make([]visualGroup, 0)}
	if visualLimit < 1 {
		visualLimit = 5000
	}
	captureLimit := visualLimit * 2
	if captureLimit > 40000 {
		captureLimit = 40000
	}
	imageCandidates := imageHeap{}
	sizeCounts := make(map[int64]int)
	err := filepath.WalkDir(root, func(full string, entry fs.DirEntry, walkErr error) error {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		if walkErr != nil {
			result.SkippedDirs++
			return nil
		}
		if full == root {
			return nil
		}
		rel, err := filepath.Rel(root, full)
		if err != nil {
			return nil
		}
		if entry.IsDir() {
			result.Folders++
			if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, true) {
				return filepath.SkipDir
			}
			return nil
		}
		if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, false) {
			return nil
		}
		info, err := entry.Info()
		if err != nil || !info.Mode().IsRegular() {
			return nil
		}
		rec := fileRecord{
			Rel: filepath.ToSlash(rel), Name: entry.Name(), Size: info.Size(),
			MTime:   float64(info.ModTime().UnixNano()) / 1e9,
			MTimeNS: info.ModTime().UnixNano(), info: info,
		}
		result.Scanned++
		if visual && imageExts[strings.ToLower(filepath.Ext(entry.Name()))] {
			result.ImageCount++
			retainImageCandidate(&imageCandidates, rec, captureLimit)
		}
		sizeCounts[info.Size()]++
		return nil
	})
	if err != nil {
		return result, err
	}
	if visual {
		result.Images = []fileRecord(imageCandidates)
		sort.Slice(result.Images, func(i, j int) bool { return imageBetter(result.Images[i], result.Images[j]) })
		result.VisualSkipped = result.ImageCount - len(result.Images)
	}

	candidateCount := 0
	for _, count := range sizeCounts {
		if count > 1 {
			candidateCount += count
		}
	}
	result.Candidates = candidateCount
	if candidateCount == 0 && !visual {
		return result, nil
	}
	// Even with no equal-size exact candidates, deep visual mode must still run.
	if workers < 1 {
		workers = 1
	}
	if workers > 8 {
		workers = 8
	}
	if workers > runtime.NumCPU() {
		workers = runtime.NumCPU()
	}
	if workers < 1 {
		workers = 1
	}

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
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if walkErr != nil || full == root {
				return nil
			}
			rel, err := filepath.Rel(root, full)
			if err != nil {
				return nil
			}
			if entry.IsDir() {
				if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, true) {
					return filepath.SkipDir
				}
				return nil
			}
			if (!includeHidden && strings.HasPrefix(entry.Name(), ".")) || isNoise(rel, false) {
				return nil
			}
			info, err := entry.Info()
			if err != nil || !info.Mode().IsRegular() || sizeCounts[info.Size()] < 2 {
				return nil
			}
			rec := fileRecord{Rel: filepath.ToSlash(rel), Name: entry.Name(), Size: info.Size(),
				MTime: float64(info.ModTime().UnixNano()) / 1e9, MTimeNS: info.ModTime().UnixNano(), info: info}
			select {
			case <-ctx.Done():
				return ctx.Err()
			case jobs <- rec:
			}
			return nil
		})
	}()
	go func() { wg.Wait(); close(results) }()

	groups := make(map[string][]fileRecord)
	for item := range results {
		if item.err != nil {
			if ctx.Err() == nil {
				result.Failed++
			}
			continue
		}
		result.Hashed++
		key := fmt.Sprintf("%d:%s", item.record.Size, item.record.Hash)
		groups[key] = append(groups[key], item.record)
	}
	if ctx.Err() != nil {
		return result, ctx.Err()
	}

	for _, files := range groups {
		physical := make([]fileRecord, 0, len(files))
		for _, candidate := range files {
			duplicateInode := false
			for _, existing := range physical {
				if os.SameFile(candidate.info, existing.info) {
					duplicateInode = true
					break
				}
			}
			if !duplicateInode {
				physical = append(physical, candidate)
			}
		}
		if len(physical) < 2 {
			continue
		}
		sort.Slice(physical, func(i, j int) bool {
			if physical[i].MTimeNS != physical[j].MTimeNS {
				return physical[i].MTimeNS > physical[j].MTimeNS
			}
			return strings.ToLower(physical[i].Rel) < strings.ToLower(physical[j].Rel)
		})
		publicFiles := make([]fileRecord, len(physical))
		for i, rec := range physical {
			rec.info = nil
			publicFiles[i] = rec
		}
		size := physical[0].Size
		result.Groups = append(result.Groups, groupRecord{
			Hash: physical[0].Hash, Size: size, Files: publicFiles,
			Copies: len(publicFiles), WastedBytes: size * int64(len(publicFiles)-1),
		})
	}
	sort.Slice(result.Groups, func(i, j int) bool {
		if result.Groups[i].WastedBytes != result.Groups[j].WastedBytes {
			return result.Groups[i].WastedBytes > result.Groups[j].WastedBytes
		}
		if result.Groups[i].Size != result.Groups[j].Size {
			return result.Groups[i].Size > result.Groups[j].Size
		}
		return result.Groups[i].Hash < result.Groups[j].Hash
	})
	if visual && len(result.Images) > 0 {
		// Exact groups own their extra copies. Keep one exact representative eligible
		// for visual matching so the same source cannot be offered twice.
		exactCopies := make(map[string]struct{})
		for _, group := range result.Groups {
			for index, file := range group.Files {
				if index > 0 {
					exactCopies[file.Rel] = struct{}{}
				}
			}
		}
		visualRecords := make([]fileRecord, 0, len(result.Images))
		for _, record := range result.Images {
			if _, duplicate := exactCopies[record.Rel]; !duplicate {
				visualRecords = append(visualRecords, record)
			}
		}
		visualGroups, done, skipped, note, visualErr := visualScan(ctx, root, visualRecords, workers, visualLimit)
		if visualErr != nil {
			return result, visualErr
		}
		result.VisualGroups = visualGroups
		result.VisualDone = done
		result.VisualSkipped += skipped
		result.VisualNote = note
	}
	for i := range result.Images {
		result.Images[i].info = nil
	}
	return result, nil
}

func imageHash(ctx context.Context, ffmpeg, path string) ([4]uint64, error) {
	var value [4]uint64
	cmd := exec.CommandContext(ctx, ffmpeg, "-v", "error", "-nostdin", "-i", path,
		"-vf", "scale=17:16:flags=area,format=gray", "-frames:v", "1",
		"-f", "rawvideo", "-pix_fmt", "gray", "pipe:1")
	out, err := cmd.Output()
	if err != nil {
		return value, err
	}
	if len(out) != 17*16 {
		return value, fmt.Errorf("decoder returned %d bytes, expected 272", len(out))
	}
	for y := 0; y < 16; y++ {
		row := out[y*17 : (y+1)*17]
		for x := 0; x < 16; x++ {
			if row[x] > row[x+1] {
				bit := y*16 + x
				value[bit/64] |= uint64(1) << uint(bit%64)
			}
		}
	}
	return value, nil
}

func visualScan(ctx context.Context, root string, records []fileRecord, workers, limit int) ([]visualGroup, int, int, string, error) {
	groups := make([]visualGroup, 0)
	ffmpeg, err := exec.LookPath("ffmpeg")
	if err != nil {
		return groups, 0, len(records), "FFmpeg is unavailable; visual matching was skipped.", nil
	}
	selected := append([]fileRecord(nil), records...)
	sort.Slice(selected, func(i, j int) bool {
		if selected[i].Size != selected[j].Size {
			return selected[i].Size > selected[j].Size
		}
		if selected[i].MTimeNS != selected[j].MTimeNS {
			return selected[i].MTimeNS > selected[j].MTimeNS
		}
		return strings.ToLower(selected[i].Rel) < strings.ToLower(selected[j].Rel)
	})
	if limit < 1 {
		limit = 5000
	}
	skipped := 0
	if len(selected) > limit {
		skipped = len(selected) - limit
		selected = selected[:limit]
	}
	if len(selected) == 0 {
		return groups, 0, skipped, "", nil
	}
	if workers < 1 {
		workers = 1
	}
	if workers > 2 {
		workers = 2
	}
	if workers > runtime.NumCPU() {
		workers = runtime.NumCPU()
	}
	if workers < 1 {
		workers = 1
	}
	jobs := make(chan visualWork, workers*2)
	results := make(chan visualResult, workers*2)
	var wg sync.WaitGroup
	for i := 0; i < workers; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for work := range jobs {
				full := filepath.Join(root, filepath.FromSlash(work.record.Rel))
				value, hashErr := imageHash(ctx, ffmpeg, full)
				if hashErr != nil {
					results <- visualResult{index: work.index, err: hashErr}
					continue
				}
				hashed, hashErr := hashFile(ctx, root, full, work.record.info)
				if hashErr != nil {
					results <- visualResult{index: work.index, err: hashErr}
					continue
				}
				results <- visualResult{index: work.index, value: value, file: visualFile{
					Rel: hashed.Rel, Name: hashed.Name, Size: hashed.Size, MTime: hashed.MTime, MTimeNS: hashed.MTimeNS,
					SHA256: hashed.Hash, Fingerprint: fmt.Sprintf("%016x%016x%016x%016x", value[3], value[2], value[1], value[0]),
				}}
			}
		}()
	}
	go func() {
		defer close(jobs)
		for i, record := range selected {
			select {
			case <-ctx.Done():
				return
			case jobs <- visualWork{index: i, record: record}:
			}
		}
	}()
	go func() { wg.Wait(); close(results) }()
	valid := make([]visualResult, 0, len(selected))
	done := 0
	for item := range results {
		done++
		if item.err == nil {
			valid = append(valid, item)
		}
	}
	if ctx.Err() != nil {
		return groups, done, skipped, "", ctx.Err()
	}
	sort.Slice(valid, func(i, j int) bool {
		if valid[i].file.Size != valid[j].file.Size {
			return valid[i].file.Size > valid[j].file.Size
		}
		if valid[i].file.MTimeNS != valid[j].file.MTimeNS {
			return valid[i].file.MTimeNS > valid[j].file.MTimeNS
		}
		return strings.ToLower(valid[i].file.Rel) < strings.ToLower(valid[j].file.Rel)
	})
	components, distances := visualClusters(valid, 18)
	for rootIndex, members := range components {
		unique := make(map[string]bool, len(members))
		files := make([]visualFile, 0, len(members))
		for _, index := range members {
			file := valid[index].file
			if unique[file.SHA256] {
				continue
			}
			unique[file.SHA256] = true
			files = append(files, file)
		}
		if len(files) < 2 {
			continue
		}
		sort.Slice(files, func(i, j int) bool {
			if files[i].Size != files[j].Size {
				return files[i].Size > files[j].Size
			}
			if files[i].MTimeNS != files[j].MTimeNS {
				return files[i].MTimeNS > files[j].MTimeNS
			}
			return strings.ToLower(files[i].Rel) < strings.ToLower(files[j].Rel)
		})
		rels := make([]string, len(files))
		var wasted int64
		for i, file := range files {
			rels[i] = file.Rel
			if i > 0 {
				wasted += file.Size
			}
		}
		sort.Strings(rels)
		groupHash := sha256.Sum256([]byte(strings.Join(rels, "\n")))
		similarity := 100 - (distances[rootIndex]*100+128)/256
		if similarity < 0 {
			similarity = 0
		}
		groups = append(groups, visualGroup{
			Hash: "visual:" + hex.EncodeToString(groupHash[:]), Size: files[0].Size, Files: files,
			Copies: len(files), WastedBytes: wasted, Similarity: similarity,
		})
	}
	sort.Slice(groups, func(i, j int) bool {
		if groups[i].WastedBytes != groups[j].WastedBytes {
			return groups[i].WastedBytes > groups[j].WastedBytes
		}
		if groups[i].Size != groups[j].Size {
			return groups[i].Size > groups[j].Size
		}
		return groups[i].Hash < groups[j].Hash
	})
	return groups, done, skipped, "", nil
}

func fingerprintOne(ctx context.Context, path string, visual bool) (map[string]interface{}, error) {
	abs, err := filepath.Abs(path)
	if err != nil {
		return nil, err
	}
	info, err := os.Stat(abs)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("not a regular file")
	}
	root := filepath.Dir(abs)
	hashed, err := hashFile(ctx, root, abs, info)
	if err != nil {
		return nil, err
	}
	payload := map[string]interface{}{"Hash": hashed.Hash, "Size": hashed.Size}
	if visual {
		ffmpeg, lookErr := exec.LookPath("ffmpeg")
		if lookErr != nil {
			return nil, lookErr
		}
		value, hashErr := imageHash(ctx, ffmpeg, abs)
		if hashErr != nil {
			return nil, hashErr
		}
		payload["Fingerprint"] = fmt.Sprintf("%016x%016x%016x%016x", value[3], value[2], value[1], value[0])
	}
	return payload, nil
}

func main() {
	root := flag.String("root", ".", "file root to scan")
	includeHidden := flag.Bool("include-hidden", true, "include hidden files and folders")
	visual := flag.Bool("visual", false, "include image inventory for visual matching")
	workers := flag.Int("workers", 4, "maximum hashing workers (1-8)")
	visualLimit := flag.Int("visual-limit", 5000, "maximum images to fingerprint during deep visual scan")
	hashPath := flag.String("hash", "", "hash one file with SHA-256 and emit JSON")
	fingerprintPath := flag.String("fingerprint", "", "fingerprint one image and emit JSON")
	showVersion := flag.Bool("version", false, "print version")
	flag.Parse()
	if *showVersion {
		fmt.Println(version)
		return
	}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if *hashPath != "" || *fingerprintPath != "" {
		path := *hashPath
		visual := false
		if *fingerprintPath != "" {
			path = *fingerprintPath
			visual = true
		}
		payload, err := fingerprintOne(ctx, path, visual)
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		if err := json.NewEncoder(os.Stdout).Encode(payload); err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		return
	}
	abs, err := filepath.Abs(*root)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(2)
	}
	// Termux shared storage is commonly a symlink; resolve the root so WalkDir descends into it.
	if resolved, resolveErr := filepath.EvalSymlinks(abs); resolveErr == nil {
		abs = resolved
	}
	result, err := scan(ctx, abs, *includeHidden, *visual, *workers, *visualLimit)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	enc := json.NewEncoder(os.Stdout)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(result); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
