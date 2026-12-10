package media

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"io"
	"os"
	"path"
	"regexp"
)

const MaxOriginalBytes = 20 << 20

var ErrInvalidPath = errors.New("invalid image storage path")
var originalPath = regexp.MustCompile("^images/src/[a-f0-9]{64}\\.[A-Za-z0-9]{1,10}$")
var thumbnailPath = regexp.MustCompile("^images/thumbnails/[A-Za-z0-9_-]{1,80}/[a-f0-9]{64}$")

func ValidPath(p string) bool { return originalPath.MatchString(p) || thumbnailPath.MatchString(p) }

type Blobs interface {
	Get(context.Context, string) ([]byte, error)
	Put(context.Context, string, []byte, string) error
}
type Local struct{ root *os.Root }

func OpenLocal(dir string) (*Local, error) {
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return nil, err
	}
	return &Local{root: root}, nil
}
func (l *Local) Close() error { return l.root.Close() }
func (l *Local) Get(ctx context.Context, key string) ([]byte, error) {
	if !ValidPath(key) {
		return nil, ErrInvalidPath
	}
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	f, err := l.root.Open(key)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Size() > MaxOriginalBytes {
		return nil, ErrInvalidPath
	}
	b, err := io.ReadAll(io.LimitReader(f, MaxOriginalBytes+1))
	if err != nil {
		return nil, err
	}
	if len(b) > MaxOriginalBytes {
		return nil, ErrInvalidPath
	}
	return b, nil
}
func (l *Local) Put(ctx context.Context, key string, data []byte, _ string) error {
	if !ValidPath(key) || len(data) == 0 || len(data) > MaxOriginalBytes {
		return ErrInvalidPath
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	dir := path.Dir(key)
	if err := l.root.MkdirAll(dir, 0700); err != nil {
		return err
	}
	entropy := make([]byte, 16)
	if _, err := rand.Read(entropy); err != nil {
		return err
	}
	tmp := dir + "/.upload-" + hex.EncodeToString(entropy)
	f, err := l.root.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600)
	if err != nil {
		return err
	}
	defer l.root.Remove(tmp)
	_, err = f.Write(data)
	if err == nil {
		err = f.Sync()
	}
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return l.root.Rename(tmp, key)
}
