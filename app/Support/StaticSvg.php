<?php

namespace App\Support;

use DOMDocument;
use DOMElement;
use DOMXPath;

final class StaticSvg
{
    private const SVG_NS = 'http://www.w3.org/2000/svg';
    private const XLINK_NS = 'http://www.w3.org/1999/xlink';

    private const ELEMENTS = [
        'svg', 'g', 'defs', 'symbol', 'use', 'path', 'rect', 'circle',
        'ellipse', 'line', 'polyline', 'polygon', 'text', 'tspan',
        'textPath', 'title', 'desc', 'clipPath', 'mask', 'pattern',
        'linearGradient', 'radialGradient', 'stop', 'marker',
    ];

    private const ATTRIBUTES = [
        'id', 'class', 'version', 'width', 'height', 'viewBox', 'preserveAspectRatio',
        'x', 'y', 'x1', 'y1', 'x2', 'y2', 'cx', 'cy', 'r', 'rx', 'ry', 'd', 'points',
        'dx', 'dy', 'rotate', 'textLength', 'lengthAdjust', 'startOffset',
        'gradientUnits', 'gradientTransform', 'spreadMethod', 'fx', 'fy', 'fr', 'offset',
        'patternUnits', 'patternContentUnits', 'patternTransform',
        'clipPathUnits', 'maskUnits', 'maskContentUnits',
        'markerUnits', 'markerWidth', 'markerHeight', 'refX', 'refY', 'orient',
        'transform', 'style', 'href', 'role', 'aria-label', 'aria-hidden',
    ];

    private const PRESENTATION = [
        'fill', 'fill-opacity', 'fill-rule', 'stroke', 'stroke-width',
        'stroke-opacity', 'stroke-linecap', 'stroke-linejoin', 'stroke-miterlimit',
        'stroke-dasharray', 'stroke-dashoffset', 'opacity', 'color',
        'stop-color', 'stop-opacity', 'clip-path', 'clip-rule', 'mask',
        'marker-start', 'marker-mid', 'marker-end', 'display', 'visibility',
        'font-family', 'font-size', 'font-style', 'font-weight', 'text-anchor',
        'dominant-baseline', 'alignment-baseline', 'letter-spacing', 'word-spacing',
        'vector-effect', 'paint-order', 'shape-rendering', 'text-rendering',
        'overflow', 'direction', 'unicode-bidi', 'color-interpolation',
    ];

    /**
     * Оригиналы публичны в S3. Разрешаем только статическое SVG,
     * без скриптов, HTML, внешних ресурсов, DTD и таблиц стилей.
     * Валидный файл сохраняется байт-в-байт без растеризации.
     */
    public static function isSafe(string $source): bool
    {
        if ($source === '' || str_contains($source, "\0")
            || preg_match('//u', $source) !== 1
            || stripos($source, '<!DOCTYPE') !== false
            || stripos($source, '<!ENTITY') !== false) {
            return false;
        }

        $document = new DOMDocument();
        if (! @$document->loadXML($source, LIBXML_NONET)
            || $document->doctype !== null
            || $document->documentElement?->localName !== 'svg'
            || $document->documentElement?->namespaceURI !== self::SVG_NS) {
            return false;
        }

        $xpath = new DOMXPath($document);
        if ($xpath->query('//processing-instruction()')->length !== 0) {
            return false;
        }

        foreach ($document->getElementsByTagName('*') as $element) {
            if (! self::safeElement($element)) {
                return false;
            }
        }

        return true;
    }

    private static function safeElement(DOMElement $element): bool
    {
        if ($element->namespaceURI !== self::SVG_NS
            || ! in_array($element->localName, self::ELEMENTS, true)) {
            return false;
        }

        foreach ($element->attributes as $attribute) {
            $name = $attribute->localName;
            $value = $attribute->value;
            if ($attribute->namespaceURI === 'http://www.w3.org/2000/xmlns/') {
                continue;
            }

            if ($attribute->namespaceURI === 'http://www.w3.org/XML/1998/namespace'
                && in_array($name, ['space', 'lang'], true)) {
                continue;
            }

            if ($attribute->namespaceURI !== null
                && ! ($attribute->namespaceURI === self::XLINK_NS && $name === 'href')) {
                return false;
            }

            if ($name === 'href') {
                if (preg_match('/^#[A-Za-z0-9_.:-]+$/D', $value) !== 1) {
                    return false;
                }
            } elseif ($name === 'style') {
                foreach (explode(';', $value) as $declaration) {
                    if (trim($declaration) === '') {
                        continue;
                    }
                    $parts = explode(':', $declaration, 2);
                    if (count($parts) !== 2
                        || ! in_array(trim($parts[0]), self::PRESENTATION, true)
                        || ! self::safePresentation($parts[1])) {
                        return false;
                    }
                }
            } elseif (in_array($name, self::PRESENTATION, true)) {
                if (! self::safePresentation($value)) {
                    return false;
                }
            } elseif (! in_array($name, self::ATTRIBUTES, true)) {
                return false;
            }
        }

        return true;
    }

    private static function safePresentation(string $value): bool
    {
        // Только локальные ссылки на defs и обычные CSS-цвета.
        // Запрещаем escape-последовательности, комментарии и другие функции.
        $value = preg_replace('/url\(\s*(["\x27]?)#[A-Za-z0-9_.:-]+\1\s*\)/i', '', $value);
        $value = preg_replace('/(?:rgba?|hsla?)\([0-9.,%+\-\/\s]+\)/i', '', $value ?? '');

        return $value !== null
            && ! preg_match('/[()\\\\@{};<>]|\/\*/', $value);
    }
}
