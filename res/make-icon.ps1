# 从 assets/logo-src/music-player-icon.svg 的几何参数生成多尺寸 ICO 和 PNG。
# 图形是纯几何（圆角矩形 + 圆弧 + 圆 + 圆角矩形），直接按坐标画，
# 不依赖任何 SVG 渲染器。改动 logo 时同步改下面的常量再跑一次：
#   pwsh -File res/make-icon.ps1

Add-Type -AssemblyName System.Drawing

$root = Split-Path $PSScriptRoot -Parent
$sizes = 16, 20, 24, 32, 40, 48, 64, 96, 128, 256, 512
$ss = 4          # 超采样倍数
$green = [System.Drawing.Color]::FromArgb(255, 0, 185, 107)
$white = [System.Drawing.Color]::White

function New-RoundRectPath([single]$x, [single]$y, [single]$w, [single]$h, [single]$r) {
    $p = New-Object System.Drawing.Drawing2D.GraphicsPath
    $d = $r * 2
    $p.AddArc($x, $y, $d, $d, 180, 90)
    $p.AddArc($x + $w - $d, $y, $d, $d, 270, 90)
    $p.AddArc($x + $w - $d, $y + $h - $d, $d, $d, 0, 90)
    $p.AddArc($x, $y + $h - $d, $d, $d, 90, 90)
    $p.CloseFigure()
    return $p
}

function New-IconBitmap([int]$size) {
    $big = $size * $ss
    $bmp = New-Object System.Drawing.Bitmap($big, $big, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
    $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $g.Clear([System.Drawing.Color]::Transparent)

    # 512 坐标系 -> 当前画布
    $k = $big / 512.0
    $g.ScaleTransform($k, $k)

    # 底板：圆角矩形 512x512 r=112
    $plate = New-RoundRectPath 0 0 512 512 112
    $brush = New-Object System.Drawing.SolidBrush($green)
    $whiteBrush = New-Object System.Drawing.SolidBrush($white)
    $g.FillPath($brush, $plate)

    # 头梁：以 (256,284) 为心 r=114 的上半圆弧，线宽 34
    $pen = New-Object System.Drawing.Pen($white, 34)
    $pen.StartCap = [System.Drawing.Drawing2D.LineCap]::Round
    $pen.EndCap = [System.Drawing.Drawing2D.LineCap]::Round
    $g.DrawArc($pen, 256 - 114, 284 - 114, 228, 228, 180, 180)

    # 左耳罩：圆
    $g.FillEllipse($whiteBrush, 142 - 54, 306 - 54, 108, 108)
    # 右耳罩：圆角方形
    $cup = New-RoundRectPath 316 252 108 108 34
    $g.FillPath($whiteBrush, $cup)

    # 耳罩内芯（用底色挖空）
    $g.FillEllipse($brush, 142 - 20, 306 - 20, 40, 40)
    $hole = New-RoundRectPath 350 286 40 40 10
    $g.FillPath($brush, $hole)

    $pen.Dispose(); $brush.Dispose(); $whiteBrush.Dispose(); $plate.Dispose(); $cup.Dispose(); $hole.Dispose()
    $g.Dispose()

    if ($ss -eq 1) { return $bmp }

    $out = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $og = [System.Drawing.Graphics]::FromImage($out)
    $og.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
    $og.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
    $og.CompositingQuality = [System.Drawing.Drawing2D.CompositingQuality]::HighQuality
    $og.DrawImage($bmp, 0, 0, $size, $size)
    $og.Dispose(); $bmp.Dispose()
    return $out
}

function Get-PngBytes([System.Drawing.Bitmap]$bmp) {
    $ms = New-Object System.IO.MemoryStream
    $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
    $bytes = $ms.ToArray()
    $ms.Dispose()
    return , $bytes
}

$pngs = @{}
foreach ($s in $sizes) {
    $bmp = New-IconBitmap $s
    $pngs[$s] = Get-PngBytes $bmp
    if ($s -eq 256 -or $s -eq 512) {
        $bmp.Save((Join-Path $root "res\app-icon-$s.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    }
    $bmp.Dispose()
}

# 组装 ICO：每个尺寸一段 PNG（Vista 以后原生支持 PNG 负载）
$icoSizes = $sizes | Where-Object { $_ -le 256 }
$ms = New-Object System.IO.MemoryStream
$bw = New-Object System.IO.BinaryWriter($ms)
$bw.Write([UInt16]0)                 # reserved
$bw.Write([UInt16]1)                 # type = icon
$bw.Write([UInt16]$icoSizes.Count)   # count

$offset = 6 + 16 * $icoSizes.Count
foreach ($s in $icoSizes) {
    $data = $pngs[$s]
    $dim = if ($s -ge 256) { 0 } else { $s }   # 256 记作 0
    $bw.Write([Byte]$dim)            # width
    $bw.Write([Byte]$dim)            # height
    $bw.Write([Byte]0)               # palette
    $bw.Write([Byte]0)               # reserved
    $bw.Write([UInt16]1)             # planes
    $bw.Write([UInt16]32)            # bpp
    $bw.Write([UInt32]$data.Length)  # size
    $bw.Write([UInt32]$offset)       # offset
    $offset += $data.Length
}
foreach ($s in $icoSizes) { $bw.Write($pngs[$s]) }
$bw.Flush()
[System.IO.File]::WriteAllBytes((Join-Path $root "res\app-icon.ico"), $ms.ToArray())
$bw.Dispose(); $ms.Dispose()

# 512 PNG 也覆盖 assets/images/logo.png（关于页用）
$logo = New-IconBitmap 256
$logo.Save((Join-Path $root "assets\images\logo.png"), [System.Drawing.Imaging.ImageFormat]::Png)
$logo.Dispose()

Write-Output "ico: $((Get-Item (Join-Path $root 'res\app-icon.ico')).Length) bytes / sizes: $($icoSizes -join ',')"