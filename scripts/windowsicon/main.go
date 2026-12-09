// Command windowsicon produces a multi-resolution Windows ICO from the
// approved scanner/warehouse artwork. It runs only on the build machine.
package main

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	_ "image/jpeg"
	_ "image/png"
	"os"

	"golang.org/x/image/draw"
)

var sizes = []int{16, 20, 24, 32, 40, 48, 64, 96, 128, 256}

func put(b *bytes.Buffer, v any) {
	if err := binary.Write(b, binary.LittleEndian, v); err != nil {
		panic(err)
	}
}

// A 32-bit DIB frame works with both Explorer and NSIS, including older
// versions of the resource compiler. Pixels and the AND mask are bottom-up.
func frame(source image.Image, size int) []byte {
	pixels := image.NewNRGBA(image.Rect(0, 0, size, size))
	draw.CatmullRom.Scale(pixels, pixels.Bounds(), source, source.Bounds(), draw.Src, nil)
	rowMask := ((size + 31) / 32) * 4
	mask := make([]byte, rowMask*size)
	var b bytes.Buffer
	put(&b, uint32(40))
	put(&b, int32(size))
	put(&b, int32(size*2))
	put(&b, uint16(1))
	put(&b, uint16(32))
	put(&b, uint32(0))
	put(&b, uint32(size*size*4))
	for j := 0; j < 4; j++ {
		put(&b, uint32(0))
	}
	for y := size - 1; y >= 0; y-- {
		for x := 0; x < size; x++ {
			p := pixels.NRGBAAt(x, y)
			b.Write([]byte{p.B, p.G, p.R, p.A})
			if p.A == 0 {
				mask[(size-1-y)*rowMask+x/8] |= 1 << (7 - uint(x%8))
			}
		}
	}
	b.Write(mask)
	return b.Bytes()
}

func icon(large, small image.Image) []byte {
	var b bytes.Buffer
	put(&b, uint16(0))
	put(&b, uint16(1))
	put(&b, uint16(len(sizes)))
	offset := 6 + 16*len(sizes)
	frames := make([][]byte, 0, len(sizes))
	for _, n := range sizes {
		source := large
		if n < 64 {
			source = small
		}
		f := frame(source, n)
		b.Write([]byte{byte(n), byte(n), 0, 0})
		put(&b, uint16(1))
		put(&b, uint16(32))
		put(&b, uint32(len(f)))
		put(&b, uint32(offset))
		offset += len(f)
		frames = append(frames, f)
	}
	for _, f := range frames {
		b.Write(f)
	}
	return b.Bytes()
}

func load(path string) image.Image {
	f, err := os.Open(path)
	if err != nil {
		panic(err)
	}
	defer f.Close()
	im, _, err := image.Decode(f)
	if err != nil {
		panic(err)
	}
	if im.Bounds().Dx() != im.Bounds().Dy() {
		panic("icon artwork must be square")
	}
	return im
}

func main() {
	if len(os.Args) != 4 {
		fmt.Fprintln(os.Stderr, "usage: windowsicon large.png small.png output.ico")
		os.Exit(2)
	}
	large, small := load(os.Args[1]), load(os.Args[2])
	if err := os.WriteFile(os.Args[3], icon(large, small), 0644); err != nil {
		panic(err)
	}
}
