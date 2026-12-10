// Package s3store implements signed S3 GET/PUT with no runtime dependencies.
package s3store

import (
	"bytes"
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/hex"
	"encoding/xml"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"io"
	"net/http"
	"net/url"
	"os"
	"regexp"
	"strings"
	"time"
)

var bucketPattern = regexp.MustCompile("^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$")
var keyPattern = regexp.MustCompile("^[A-Za-z0-9_./-]+$")

type Client struct {
	cfg      appconfig.S3
	endpoint url.URL
	http     *http.Client
}

func New(c appconfig.S3) (*Client, error) {
	u, e := url.Parse(c.Endpoint)
	if e != nil || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || (u.Scheme != "https" && u.Scheme != "http") || !bucketPattern.MatchString(c.Bucket) || c.AccessKey == "" || c.SecretKey == "" || c.Region == "" {
		return nil, errors.New("invalid S3 configuration")
	}
	if u.RawPath != "" || strings.Contains(u.Path, "..") || !keyPattern.MatchString(strings.Trim(u.Path, "/")+"/") {
		return nil, errors.New("invalid S3 endpoint path")
	}
	return &Client{cfg: c, endpoint: *u, http: &http.Client{Timeout: 20 * time.Minute, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}}, nil
}
func (c *Client) objectURL(key string) (url.URL, error) {
	if len(key) > 1024 || !keyPattern.MatchString(key) || strings.HasPrefix(key, "/") {
		return url.URL{}, errors.New("invalid S3 object key")
	}
	for _, p := range strings.Split(key, "/") {
		if p == "" || p == "." || p == ".." {
			return url.URL{}, errors.New("invalid S3 object key")
		}
	}
	u := c.endpoint
	if c.cfg.PathStyle {
		u.Path = strings.TrimRight(u.Path, "/") + "/" + c.cfg.Bucket + "/" + key
	} else {
		u.Host = c.cfg.Bucket + "." + u.Host
		u.Path = strings.TrimRight(u.Path, "/") + "/" + key
	}
	return u, nil
}
func hexSHA(b []byte) string { h := sha256.Sum256(b); return hex.EncodeToString(h[:]) }
func mac(key []byte, s string) []byte {
	h := hmac.New(sha256.New, key)
	h.Write([]byte(s))
	return h.Sum(nil)
}
func (c *Client) sign(r *http.Request, payload string, now time.Time) {
	now = now.UTC()
	stamp := now.Format("20060102T150405Z")
	day := now.Format("20060102")
	r.Header.Set("X-Amz-Date", stamp)
	r.Header.Set("X-Amz-Content-Sha256", payload)
	signed := "host;x-amz-content-sha256;x-amz-date"
	headers := "host:" + r.URL.Host + "\nx-amz-content-sha256:" + payload + "\nx-amz-date:" + stamp + "\n"
	canonical := r.Method + "\n" + r.URL.EscapedPath() + "\n" + strings.ReplaceAll(r.URL.Query().Encode(), "+", "%20") + "\n" + headers + "\n" + signed + "\n" + payload
	scope := day + "/" + c.cfg.Region + "/s3/aws4_request"
	msg := "AWS4-HMAC-SHA256\n" + stamp + "\n" + scope + "\n" + hexSHA([]byte(canonical))
	key := mac(mac(mac(mac([]byte("AWS4"+c.cfg.SecretKey), day), c.cfg.Region), "s3"), "aws4_request")
	sig := hex.EncodeToString(mac(key, msg))
	r.Header.Set("Authorization", "AWS4-HMAC-SHA256 Credential="+c.cfg.AccessKey+"/"+scope+", SignedHeaders="+signed+", Signature="+sig)
}
func (c *Client) request(ctx context.Context, method, key, payload, contentType string, body io.Reader, size int64) (*http.Response, error) {
	u, e := c.objectURL(key)
	if e != nil {
		return nil, e
	}
	r, e := http.NewRequestWithContext(ctx, method, u.String(), body)
	if e != nil {
		return nil, errors.New("cannot construct S3 request")
	}
	if body != nil {
		r.ContentLength = size
		r.Header.Set("Content-Type", contentType)
	}
	c.sign(r, payload, time.Now())
	res, e := c.http.Do(r)
	if e != nil {
		return nil, fmt.Errorf("S3 transport failure: %T", e)
	}
	if res.StatusCode >= 200 && res.StatusCode < 300 {
		return res, nil
	}
	res.Body.Close()
	if res.StatusCode == 404 {
		return nil, os.ErrNotExist
	}
	return nil, fmt.Errorf("S3 returned HTTP %d", res.StatusCode)
}
func (c *Client) Open(ctx context.Context, key string) (io.ReadCloser, int64, error) {
	r, e := c.request(ctx, http.MethodGet, key, hexSHA(nil), "", nil, 0)
	if e != nil {
		return nil, 0, e
	}
	return r.Body, r.ContentLength, nil
}
func (c *Client) Put(ctx context.Context, key string, src io.ReadSeeker, size int64, contentType string) error {
	if size < 1 || size > 5*1024*1024*1024 {
		return errors.New("S3 object size outside single PUT limit")
	}
	if _, e := src.Seek(0, io.SeekStart); e != nil {
		return e
	}
	h := sha256.New()
	n, e := io.Copy(h, io.LimitReader(src, size+1))
	if e != nil {
		return e
	}
	if n != size {
		return errors.New("S3 upload size mismatch")
	}
	if _, e = src.Seek(0, io.SeekStart); e != nil {
		return e
	}
	r, e := c.request(ctx, http.MethodPut, key, hex.EncodeToString(h.Sum(nil)), contentType, io.LimitReader(src, size), size)
	if e != nil {
		return e
	}
	return r.Body.Close()
}
func (c *Client) PutBytes(ctx context.Context, key string, b []byte, ctype string) error {
	return c.Put(ctx, key, bytes.NewReader(b), int64(len(b)), ctype)
}
func FromConfig(c appconfig.Config, id string) (*Client, error) {
	for _, s := range c.S3 {
		if s.ID == id {
			return New(s)
		}
	}
	return nil, errors.New("unknown S3 storage")
}

type Object struct {
	Key      string
	Size     int64
	Modified time.Time
}

func (c *Client) ListBackups(ctx context.Context) ([]Object, error) {
	out := []Object{}
	token := ""
	for page := 0; page < 100; page++ {
		u := c.endpoint
		if c.cfg.PathStyle {
			u.Path = strings.TrimRight(u.Path, "/") + "/" + c.cfg.Bucket
		} else {
			u.Host = c.cfg.Bucket + "." + u.Host
			u.Path = strings.TrimRight(u.Path, "/") + "/"
		}
		q := url.Values{"list-type": {"2"}, "prefix": {"backups/"}, "max-keys": {"1000"}}
		if token != "" {
			q.Set("continuation-token", token)
		}
		u.RawQuery = strings.ReplaceAll(q.Encode(), "+", "%20")
		r, e := http.NewRequestWithContext(ctx, http.MethodGet, u.String(), nil)
		if e != nil {
			return nil, errors.New("invalid S3 list request")
		}
		c.sign(r, hexSHA(nil), time.Now())
		res, e := c.http.Do(r)
		if e != nil {
			return nil, fmt.Errorf("S3 list transport failure: %T", e)
		}
		if res.StatusCode != 200 {
			res.Body.Close()
			return nil, fmt.Errorf("S3 list returned HTTP %d", res.StatusCode)
		}
		var v struct {
			Contents []struct {
				Key          string
				Size         int64
				LastModified time.Time
			}
			IsTruncated           bool
			NextContinuationToken string
		}
		e = xml.NewDecoder(io.LimitReader(res.Body, 4<<20)).Decode(&v)
		res.Body.Close()
		if e != nil {
			return nil, errors.New("invalid S3 list response")
		}
		for _, o := range v.Contents {
			out = append(out, Object{o.Key, o.Size, o.LastModified})
		}
		if !v.IsTruncated {
			return out, nil
		}
		if v.NextContinuationToken == "" || v.NextContinuationToken == token {
			return nil, errors.New("invalid S3 continuation token")
		}
		token = v.NextContinuationToken
	}
	return nil, errors.New("too many S3 backup objects")
}
