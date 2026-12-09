# 从默认图标套系生成 Light 套系（assets/icons/light/）。
#
# 规则：
#   * 描边类图标：线宽 2 -> 1.5，端点和拐角强制圆角（和 logo 的线条语言一致，
#     logo 的线宽比例是 34/512 ≈ 1.6/24，1.5 是更标准的 Light 磅值）
#   * 实心类图标（播放/暂停、星标、视图切换的选中态）：几何不动，
#     这些是状态标记，保持实心才看得出选中
#
# 改完默认套系后重跑一次：pwsh -File res/make-icons-light.ps1

$root = Split-Path $PSScriptRoot -Parent
$srcDir = Join-Path $root "assets\icons"
$outDir = Join-Path $srcDir "light"
$stroke = "1.5"

if (-not (Test-Path $outDir)) { New-Item -ItemType Directory -Path $outDir | Out-Null }

$skip = @("hummingbird-symbolic.svg")
$count = @{ outline = 0; solid = 0 }

Get-ChildItem $srcDir -Filter *.svg -File | ForEach-Object {
    if ($skip -contains $_.Name) { return }

    $text = Get-Content $_.FullName -Raw

    if ($text -match 'stroke="currentColor"') {
        # 描边类：统一线宽 + 圆角端点
        $text = [regex]::Replace($text, 'stroke-width="[\d.]+"', "stroke-width=`"$stroke`"")
        if ($text -notmatch 'stroke-linecap=') {
            $text = $text.Replace('stroke="currentColor"', 'stroke="currentColor" stroke-linecap="round" stroke-linejoin="round"')
        }
        # 去掉制作者注释块，输出更干净
        $text = [regex]::Replace($text, '(?s)^\s*<!--.*?-->\s*', '')
        $count.outline++
    } else {
        $count.solid++
    }

    Set-Content -Path (Join-Path $outDir $_.Name) -Value $text -NoNewline
}

Write-Output "light icons: $($count.outline) outline + $($count.solid) solid -> assets/icons/light/"
Get-ChildItem $outDir | Measure-Object | ForEach-Object { "total files: $($_.Count)" }