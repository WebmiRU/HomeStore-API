// Command windowsicon produces a multi-resolution Windows ICO from the
// approved scanner/warehouse artwork. It runs only on the build machine.
package main

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	"image/color"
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

func icon(source image.Image) []byte {
	var b bytes.Buffer
	put(&b, uint16(0))
	put(&b, uint16(1))
	put(&b, uint16(len(sizes)))
	offset := 6 + 16*len(sizes)
	frames := make([][]byte, 0, len(sizes))
	for _, n := range sizes {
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

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: windowsicon source.jpg output.ico")
		os.Exit(2)
	}
	f, err := os.Open(os.Args[1])
	if err != nil {
		panic(err)
	}
	source, _, err := image.Decode(f)
	_ = f.Close()
	if err != nil {
		panic(err)
	}
	// Preserve the artwork itself. Only remove dark pixels connected to
	// the exterior, not the black scanner or shelf interiors.
	bounds := source.Bounds()
	rgba := image.NewNRGBA(image.Rect(0, 0, bounds.Dx(), bounds.Dy()))
	draw.Draw(rgba, rgba.Bounds(), source, bounds.Min, draw.Src)
	w, h := rgba.Bounds().Dx(), rgba.Bounds().Dy()
	seen := make([]bool, w*h)
	queue := make([]image.Point, 0)
	add := func(x, y int) {
		if x < 0 || y < 0 || x >= w || y >= h || seen[y*w+x] {
			return
		}
		seen[y*w+x] = true
		p := rgba.NRGBAAt(x, y)
		if p.R <= 22 && p.G <= 22 && p.B <= 22 {
			queue = append(queue, image.Pt(x, y))
			rgba.SetNRGBA(x, y, color.NRGBA{})
		}
	}
	for x := 0; x < w; x++ {
		add(x, 0)
		add(x, h-1)
	}
	for y := 0; y < h; y++ {
		add(0, y)
		add(w-1, y)
	}
	for j := 0; j < len(queue); j++ {
		p := queue[j]
		add(p.X-1, p.Y)
		add(p.X+1, p.Y)
		add(p.X, p.Y-1)
		add(p.X, p.Y+1)
	}
	if err := os.WriteFile(os.Args[2], icon(rgba), 0644); err != nil {
		panic(err)
	}
}
