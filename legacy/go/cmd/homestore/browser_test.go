package main

import "testing"

func TestBrowserURL(t *testing.T) {
	for input, want := range map[string]string{
		"0.0.0.0:8081":      "http://127.0.0.1:8081/",
		"127.0.0.1:9999":    "http://127.0.0.1:9999/",
		"[::]:8081":         "http://[::1]:8081/",
		"192.168.1.10:1234": "http://192.168.1.10:1234/",
	} {
		if got := browserURL(input); got != want {
			t.Errorf("%s: got %s want %s", input, got, want)
		}
	}
}
