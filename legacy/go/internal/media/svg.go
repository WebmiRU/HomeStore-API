package media

import (
	"bytes"
	"encoding/xml"
	"errors"
	"io"
	"regexp"
	"strings"
	"unicode/utf8"
)

const svgNS = "http://www.w3.org/2000/svg"
const xlinkNS = "http://www.w3.org/1999/xlink"
const xmlNS = "http://www.w3.org/XML/1998/namespace"

var ErrUnsafeSVG = errors.New("SVG должен содержать только безопасную статическую графику")

func wordSet(s string) map[string]bool {
	m := map[string]bool{}
	for _, v := range strings.Fields(s) {
		m[v] = true
	}
	return m
}

var elements = wordSet("svg g defs symbol use path rect circle ellipse line polyline polygon text tspan textPath title desc clipPath mask pattern linearGradient radialGradient stop marker")
var attributes = wordSet("id class version width height viewBox preserveAspectRatio x y x1 y1 x2 y2 cx cy r rx ry d points dx dy rotate textLength lengthAdjust startOffset gradientUnits gradientTransform spreadMethod fx fy fr offset patternUnits patternContentUnits patternTransform clipPathUnits maskUnits maskContentUnits markerUnits markerWidth markerHeight refX refY orient transform style href role aria-label aria-hidden")
var presentation = wordSet("fill fill-opacity fill-rule stroke stroke-width stroke-opacity stroke-linecap stroke-linejoin stroke-miterlimit stroke-dasharray stroke-dashoffset opacity color stop-color stop-opacity clip-path clip-rule mask marker-start marker-mid marker-end display visibility font-family font-size font-style font-weight text-anchor dominant-baseline alignment-baseline letter-spacing word-spacing vector-effect paint-order shape-rendering text-rendering overflow direction unicode-bidi color-interpolation")
var fragment = regexp.MustCompile("^#[A-Za-z0-9_.:-]+$")
var localURL = regexp.MustCompile("(?i)url\\(\\s*(?:#[A-Za-z0-9_.:-]+|\"#[A-Za-z0-9_.:-]+\"|'#[A-Za-z0-9_.:-]+')\\s*\\)")
var colorFunc = regexp.MustCompile("(?i)(?:rgba?|hsla?)\\([0-9.,%+\\-/\\s]+\\)")

func safePresentation(value string) bool {
	value = localURL.ReplaceAllString(value, "")
	value = colorFunc.ReplaceAllString(value, "")
	return !strings.ContainsAny(value, "()\\@{};<>") && !strings.Contains(value, "/*")
}
func safeAttribute(a xml.Attr) bool {
	name, value := a.Name.Local, a.Value
	switch a.Name.Space {
	case "xmlns":
		return value == svgNS || value == xlinkNS || value == xmlNS || value == ""
	case xmlNS:
		return name == "space" || name == "lang"
	case xlinkNS:
		if name != "href" {
			return false
		}
	case "":
		if name == "xmlns" {
			return value == svgNS || value == ""
		}
	default:
		return false
	}
	switch name {
	case "href":
		return fragment.MatchString(value)
	case "style":
		for _, decl := range strings.Split(value, ";") {
			decl = strings.TrimSpace(decl)
			if decl == "" {
				continue
			}
			k, v, ok := strings.Cut(decl, ":")
			if !ok || !presentation[strings.TrimSpace(k)] || !safePresentation(v) {
				return false
			}
		}
		return true
	default:
		if presentation[name] {
			return safePresentation(value)
		}
		return attributes[name]
	}
}

// CheckSVG allows static graphics only. The original source is never
// reserialized, sanitized in place or rasterized. Reject rather than rewrite.
func CheckSVG(source []byte) error {
	if len(source) == 0 || len(source) > MaxOriginalBytes || !utf8.Valid(source) || bytes.IndexByte(source, 0) >= 0 {
		return ErrUnsafeSVG
	}
	source = bytes.TrimPrefix(source, []byte{0xef, 0xbb, 0xbf})
	d := xml.NewDecoder(bytes.NewReader(source))
	d.Strict = true
	depth, count := 0, 0
	root, closed, declaration := false, false, false
	for {
		t, err := d.Token()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return ErrUnsafeSVG
		}
		switch x := t.(type) {
		case xml.Directive:
			return ErrUnsafeSVG
		case xml.ProcInst:
			if root || declaration || x.Target != "xml" {
				return ErrUnsafeSVG
			}
			declaration = true
		case xml.StartElement:
			if closed || x.Name.Space != svgNS || !elements[x.Name.Local] {
				return ErrUnsafeSVG
			}
			if depth == 0 {
				if root || x.Name.Local != "svg" {
					return ErrUnsafeSVG
				}
				root = true
			}
			depth++
			count++
			if depth > 128 || count > 100000 || len(x.Attr) > 256 {
				return ErrUnsafeSVG
			}
			seen := map[xml.Name]bool{}
			for _, a := range x.Attr {
				if seen[a.Name] || !safeAttribute(a) {
					return ErrUnsafeSVG
				}
				seen[a.Name] = true
			}
		case xml.EndElement:
			depth--
			if depth == 0 {
				closed = true
			}
			if depth < 0 {
				return ErrUnsafeSVG
			}
		case xml.CharData:
			if depth == 0 && strings.TrimSpace(string(x)) != "" {
				return ErrUnsafeSVG
			}
		}
	}
	if !root || !closed || depth != 0 {
		return ErrUnsafeSVG
	}
	return nil
}
