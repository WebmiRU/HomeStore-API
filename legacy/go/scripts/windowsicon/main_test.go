package main

import (
	"encoding/binary"
	"image"
	"image/color"
	"testing"
)

func TestIconUsesTwoArtworks(t *testing.T) {
	large := image.NewNRGBA(image.Rect(0, 0, 1, 1))
	small := image.NewNRGBA(image.Rect(0, 0, 1, 1))
	large.SetNRGBA(0, 0, color.NRGBA{B: 255, A: 255})
	small.SetNRGBA(0, 0, color.NRGBA{R: 255, A: 255})
	data := icon(large, small)
	if int(binary.LittleEndian.Uint16(data[4:6])) != len(sizes) {
		t.Fatal("wrong number of frames")
	}
	for i, size := range sizes {
		entry := 6 + 16*i
		off := int(binary.LittleEndian.Uint32(data[entry+12:entry+16]))
		if data[entry] != byte(size) || data[entry+1] != byte(size) {
			t.Fatalf("wrong frame dimensions: %d", size)
		}
		pixel := data[off+40:off+44]
		if size < 64 && pixel[2] != 255 || size >= 64 && pixel[0] != 255 {
			t.Fatalf("incorrect source for frame %d: %v", size, pixel)
		}
		if pixel[3] != 255 {
			t.Fatalf("alpha not preserved: %d", size)
		}
	}
}
