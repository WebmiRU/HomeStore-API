<?php

namespace Tests\Unit;

use App\Support\StaticSvg;
use PHPUnit\Framework\TestCase;

class StaticSvgTest extends TestCase
{
    public function test_accepts_static_vector_and_local_references(): void
    {
        $svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">'
            . '<defs><linearGradient id="g"><stop offset="0" stop-color="#fff"/></linearGradient></defs>'
            . '<path d="M0 0L64 64" style="fill:none;stroke:url(#g);stroke-width:2"/>'
            . '</svg>';

        self::assertTrue(StaticSvg::isSafe($svg));
    }

    public function test_rejects_active_or_external_content(): void
    {
        $prefix = '<svg xmlns="http://www.w3.org/2000/svg">';
        foreach ([
            '<script>alert(1)</script>',
            '<rect onload="alert(1)"/>',
            '<foreignObject/>',
            '<use href="https://example.com/image.svg#x"/>',
            '<rect fill="url(https://example.com/x)"/>',
            '<rect style="fill:u&#92;72l(https://example.com/x)"/>',
            '<style>@import "https://example.com/x";</style>',
            '<?xml-stylesheet href="https://example.com/x"?>',
        ] as $body) {
            self::assertFalse(StaticSvg::isSafe($prefix . $body . '</svg>'), $body);
        }

        self::assertFalse(StaticSvg::isSafe('<!DOCTYPE svg>' . $prefix . '</svg>'));
        self::assertFalse(StaticSvg::isSafe('<html/>'));
        self::assertFalse(StaticSvg::isSafe($prefix));
    }
}
