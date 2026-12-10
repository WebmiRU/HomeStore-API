package media

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/s3store"
	"io"
)

type S3Blobs struct{ Client *s3store.Client }

func (s S3Blobs) Get(ctx context.Context, key string) ([]byte, error) {
	if !ValidPath(key) {
		return nil, ErrInvalidPath
	}
	r, n, e := s.Client.Open(ctx, key)
	if e != nil {
		return nil, e
	}
	defer r.Close()
	if n > MaxOriginalBytes {
		return nil, ErrInvalidPath
	}
	b, e := io.ReadAll(io.LimitReader(r, MaxOriginalBytes+1))
	if e != nil {
		return nil, e
	}
	if len(b) > MaxOriginalBytes {
		return nil, ErrInvalidPath
	}
	return b, nil
}
func (s S3Blobs) Put(ctx context.Context, key string, data []byte, mime string) error {
	if !ValidPath(key) || len(data) == 0 || len(data) > MaxOriginalBytes {
		return ErrInvalidPath
	}
	return s.Client.PutBytes(ctx, key, data, mime)
}
