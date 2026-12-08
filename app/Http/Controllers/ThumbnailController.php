<?php

namespace App\Http\Controllers;

use App\Models\Image;
use App\Models\Thumbnail;
use App\Services\ThumbnailService;
use Illuminate\Http\Response;
use Illuminate\Support\Facades\Storage;
use RuntimeException;

class ThumbnailController extends Controller
{
    public function show(string $thumb, string $hash, ThumbnailService $thumbnails): Response
    {
        $thumbnail = Thumbnail::query()->where('key', $thumb)->first();

        abort_if($thumbnail === null, 404);

        $image = Image::query()->where('sha256', $hash)->first();

        abort_if($image === null, 404);

        // SVG уже масштабируется браузером. Для старых клиентов, которые
        // запрашивают миниатюру по sha256, отдаём тот же вектор без GD.
        if ($image->mime === 'image/svg+xml') {
            $bytes = Storage::disk('s3')->get($image->path);
            abort_if($bytes === null, 404);

            return response($bytes)
                ->header('Content-Type', 'image/svg+xml')
                ->header('X-Content-Type-Options', 'nosniff')
                ->header('Content-Security-Policy', "default-src 'none'; style-src 'unsafe-inline'; sandbox")
                ->header('Cache-Control', 'public, max-age=31536000, immutable');
        }

        $sourcePath = $image->path;

        try {
            $bytes = $thumbnails->make($sourcePath, $hash, $thumbnail);
        } catch (RuntimeException) {
            abort(404);
        }

        return response($bytes)
            ->header('Content-Type', $thumbnail->format->mime())
            ->header('Cache-Control', 'public, max-age=31536000, immutable');
    }
}
