package consolelog

import (
	"context"
	"fmt"
	"io"
	"log"
	"log/slog"
	"os"
	"strings"
	"sync"
	"time"
)

type handler struct {
	out   io.Writer
	mu    *sync.Mutex
	attrs []slog.Attr
	group string
	color bool
}

var output io.Writer = os.Stdout

func Setup(colors bool) {
	SetupWriter(os.Stdout, colors)
}

// SetupWriter is called at process startup, before any worker goroutines.
func SetupWriter(out io.Writer, colors bool) {
	output = out
	SetColors(colors)
}

func SetColors(colors bool) {
	h := &handler{out: output, mu: &sync.Mutex{}, color: colors}
	slog.SetDefault(slog.New(h))
	log.SetOutput(writer{h})
	log.SetFlags(0)
}

type writer struct{ h *handler }

func (w writer) Write(p []byte) (int, error) {
	r := slog.NewRecord(time.Now(), slog.LevelInfo, strings.TrimSpace(string(p)), 0)
	e := w.h.Handle(context.Background(), r)
	return len(p), e
}
func (h *handler) Enabled(context.Context, slog.Level) bool { return true }
func (h *handler) WithAttrs(a []slog.Attr) slog.Handler {
	n := *h
	n.attrs = append(append([]slog.Attr{}, h.attrs...), a...)
	return &n
}
func (h *handler) WithGroup(g string) slog.Handler { n := *h; n.group = h.group + g + "."; return &n }
func (h *handler) Handle(_ context.Context, r slog.Record) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	color := "37"
	success := false
	var b strings.Builder
	add := func(a slog.Attr) {
		if a.Key == "success" && a.Value.Kind() == slog.KindBool && a.Value.Bool() {
			success = true
			return
		}
		fmt.Fprintf(&b, " %s%s=%s", h.group, a.Key, a.Value.String())
	}
	for _, a := range h.attrs {
		add(a)
	}
	r.Attrs(func(a slog.Attr) bool { add(a); return true })
	switch {
	case r.Level >= slog.LevelError:
		color = "31"
	case r.Level >= slog.LevelWarn:
		color = "33"
	case success:
		color = "32"
	}
	prefix, suffix := "", ""
	if h.color {
		prefix = "\x1b[" + color + "m"
		suffix = "\x1b[0m"
	}
	_, e := fmt.Fprintf(h.out, "%s%s %-5s %s%s%s\n", prefix, r.Time.Format("2006/01/02 15:04:05"), r.Level.String(), r.Message, b.String(), suffix)
	return e
}
