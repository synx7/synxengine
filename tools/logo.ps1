# Makes assets\logo.bin and assets\icon.ico from the logo picture.
#   powershell -ExecutionPolicy Bypass -File tools\logo.ps1 -Logo assets\logo.png
param([Parameter(Mandatory)][string]$Logo)
Add-Type -AssemblyName System.Drawing
$assets = Join-Path $PSScriptRoot '..\assets'
$full = [Drawing.Bitmap]::FromFile((Resolve-Path $Logo))

# The part of the picture that is not transparent.
$l = $full.Width; $t = $full.Height; $r = 0; $b = 0
for ($y = 0; $y -lt $full.Height; $y += 2) {
    for ($x = 0; $x -lt $full.Width; $x += 2) {
        if ($full.GetPixel($x, $y).A -gt 40) {
            if ($x -lt $l) { $l = $x }; if ($x -gt $r) { $r = $x }
            if ($y -lt $t) { $t = $y }; if ($y -gt $b) { $b = $y }
        }
    }
}
# Tint the glass in the colours of the app, lighter at the top. The bright edges stay almost white.
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System; using System.Drawing;
public static class Glass {
    static int Mix(double top, double low, double down, double light) {
        double colour = (top + (low - top) * down) * (0.72 + 0.28 * Math.Min(1, light * 1.5));
        double shine = Math.Max(0, (light - 0.62) / 0.38) * 0.85;
        return (int)Math.Min(255, colour + (255 - colour) * shine);
    }
    public static void Tint(Bitmap b, int top, int bottom) {
        for (int y = 0; y < b.Height; y++) for (int x = 0; x < b.Width; x++) {
            Color p = b.GetPixel(x, y);
            if (p.A == 0) continue;
            double light = Math.Max(p.R, Math.Max(p.G, p.B)) / 255.0;
            double down = Math.Min(1, Math.Max(0, (y - top) / (double)(bottom - top)));
            b.SetPixel(x, y, Color.FromArgb(p.A, Mix(255, 226, down, light), Mix(124, 40, down, light), Mix(212, 168, down, light)));
        }
    }
}
"@
[Glass]::Tint($full, $t, $b)
$from = New-Object Drawing.Rectangle $l, $t, ($r - $l + 2), ($b - $t + 2)

function Draw([int]$w, [int]$h, [int]$iw, [int]$ih) {
    $out = New-Object Drawing.Bitmap $w, $h, ([Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [Drawing.Graphics]::FromImage($out)
    $g.InterpolationMode = 'HighQualityBicubic'; $g.PixelOffsetMode = 'HighQuality'
    $to = New-Object Drawing.Rectangle (($w - $iw) / 2), (($h - $ih) / 2), $iw, $ih
    $g.DrawImage($full, $to, $from, [Drawing.GraphicsUnit]::Pixel)
    $g.Dispose()
    $out
}

# The gallery draws it 32 x 24 points large. Twice that stays sharp on scaled monitors.
$small = Draw 64 48 64 ([int](64 * $from.Height / $from.Width))
$rgba = New-Object Collections.Generic.List[byte]
for ($y = 0; $y -lt 48; $y++) {
    for ($x = 0; $x -lt 64; $x++) { $p = $small.GetPixel($x, $y); $rgba.AddRange([byte[]]($p.R, $p.G, $p.B, $p.A)) }
}
[IO.File]::WriteAllBytes((Join-Path $assets 'logo.bin'), $rgba.ToArray())

$sizes = 16, 20, 24, 32, 48, 64, 256
$images = foreach ($n in $sizes) {
    $stream = New-Object IO.MemoryStream
    (Draw $n $n $n ([int]($n * $from.Height / $from.Width))).Save($stream, [Drawing.Imaging.ImageFormat]::Png)
    , $stream.ToArray()
}
$ico = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $ico
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
$at = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $side = [byte]($sizes[$i] % 256)
    $w.Write($side); $w.Write($side); $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$images[$i].Length); $w.Write([uint32]$at)
    $at += $images[$i].Length
}
$images | ForEach-Object { $w.Write([byte[]]$_) }
[IO.File]::WriteAllBytes((Join-Path $assets 'icon.ico'), $ico.ToArray())
"logo $($from.Width) x $($from.Height), icon $($ico.Length) bytes"
