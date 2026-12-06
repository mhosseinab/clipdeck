# Resizes the user-supplied assets/icon.png (no new artwork) into the
# formats Windows packaging needs: a multi-size .ico (PNG-compressed
# entries) and the MSIX logo sizes.
# usage: windows-icons.ps1 SOURCE_PNG OUT_DIR
param([string]$Source, [string]$OutDir)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$src = [System.Drawing.Image]::FromFile((Resolve-Path $Source))

function Resize([int]$w, [int]$h) {
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
  $side = [Math]::Min($w, $h)
  $g.DrawImage($src, [int](($w - $side) / 2), [int](($h - $side) / 2), $side, $side)
  $g.Dispose()
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  $bmp.Dispose()
  return ,$ms.ToArray()
}

# .ico: ICONDIR + ICONDIRENTRY per size, each entry a PNG stream.
$sizes = 16, 24, 32, 48, 64, 128, 256
$pngs = $sizes | ForEach-Object { ,(Resize $_ $_) }
$out = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter $out
$bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]$sizes.Count)
$offset = 6 + 16 * $sizes.Count
for ($i = 0; $i -lt $sizes.Count; $i++) {
  $s = $sizes[$i]; $len = $pngs[$i].Length
  $bw.Write([byte]($s % 256)); $bw.Write([byte]($s % 256)); $bw.Write([byte]0); $bw.Write([byte]0)
  $bw.Write([UInt16]1); $bw.Write([UInt16]32); $bw.Write([UInt32]$len); $bw.Write([UInt32]$offset)
  $offset += $len
}
foreach ($p in $pngs) { $bw.Write($p) }
[System.IO.File]::WriteAllBytes((Join-Path $OutDir 'clipdeck.ico'), $out.ToArray())

# MSIX logos.
$assets = Join-Path $OutDir 'Assets'
New-Item -ItemType Directory -Force -Path $assets | Out-Null
@{ 'Square44x44Logo.png' = 44, 44; 'Square150x150Logo.png' = 150, 150; 'StoreLogo.png' = 50, 50;
   'Square44x44Logo.targetsize-256_altform-unplated.png' = 256, 256 }.GetEnumerator() | ForEach-Object {
  [System.IO.File]::WriteAllBytes((Join-Path $assets $_.Key), (Resize $_.Value[0] $_.Value[1]))
}
$src.Dispose()
