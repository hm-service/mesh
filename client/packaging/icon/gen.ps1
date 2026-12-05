# 生成客户端图标。几何只有这一处：改这里，重跑，ico 与前端 SVG 一起更新。
# 用法: pwsh -File client/packaging/icon/gen.ps1 [-NoWrite] [-Resvg <路径>]
#
# 形态（256 网格）：240 圆角方板 + 三个白节点连成的等边三角。三态只改图元本身：
#   常规   = 三边闭合              半离线 = 缺底边（只剩两边）      脱机 = 无线、三点缩小转灰
# 小尺寸单独一档参数（节点更大、连线更粗、灰点更亮），因为 16px 下 20/256 的线只有
# 1.25px，会被抗锯齿糊成灰。.ico 每帧独立栅格化，不做整体缩放。
[CmdletBinding()]
param(
  [switch]$NoWrite,
  [string]$Resvg = 'resvg',
  [string]$WorkDir
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..\..')).Path
if (-not $WorkDir) { $WorkDir = Join-Path $root '.cache\icon-build' }

# 底板：240 见方、圆角 50，四周留 8 的安全区；纵向微渐变（上暗下亮）。
$PlateTop = '#131C2E'
$PlateBot = '#1A2436'
$LinkColor = '#38BDF8'
$NodeColor = '#FFFFFF'
# 等边三角的三个顶点（中心即节点圆心）。
$Top    = @(127.4, 61.3)
$Left   = @(56.0, 187.1)
$Right  = @(199.4, 187.1)

# 两档光学尺寸：<=24 加粗，>=32 用测量值。
$tiers = @{
  small = [pscustomobject]@{ NodeR = 27.0; LinkW = 25.0; DotR = 20.5; DotFill = '#93A4BC' }
  large = [pscustomobject]@{ NodeR = 24.6; LinkW = 20.0; DotR = 18.1; DotFill = '#64748B' }
}

function Get-Tier([int]$Size) { if ($Size -le 24) { $tiers.small } else { $tiers.large } }

function Format-Num([double]$v) { ([Math]::Round($v, 1)).ToString([Globalization.CultureInfo]::InvariantCulture) }

function New-Link([double[]]$A, [double[]]$B, [double]$Width) {
  '  <line x1="{0}" y1="{1}" x2="{2}" y2="{3}" stroke="{4}" stroke-width="{5}" stroke-linecap="round"/>' -f `
    (Format-Num $A[0]), (Format-Num $A[1]), (Format-Num $B[0]), (Format-Num $B[1]), $LinkColor, (Format-Num $Width)
}

function New-Node([double[]]$P, [double]$R, [string]$Fill) {
  '  <circle cx="{0}" cy="{1}" r="{2}" fill="{3}"/>' -f (Format-Num $P[0]), (Format-Num $P[1]), (Format-Num $R), $Fill
}

# State: normal | partial | offline
function New-Icon([string]$State, $Tier) {
  $lines = [System.Collections.Generic.List[string]]::new()
  $lines.Add('<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">')
  $lines.Add('  <defs>')
  $lines.Add('    <linearGradient id="plate" x1="0" y1="0" x2="0" y2="1">')
  $lines.Add('      <stop offset="0" stop-color="' + $PlateTop + '"/>')
  $lines.Add('      <stop offset="1" stop-color="' + $PlateBot + '"/>')
  $lines.Add('    </linearGradient>')
  $lines.Add('  </defs>')
  $lines.Add('  <rect x="8" y="8" width="240" height="240" rx="50" fill="url(#plate)"/>')
  if ($State -ne 'offline') {
    $lines.Add((New-Link $Top $Left $Tier.LinkW))
    $lines.Add((New-Link $Top $Right $Tier.LinkW))
    if ($State -eq 'normal') { $lines.Add((New-Link $Left $Right $Tier.LinkW)) }
    foreach ($p in @($Top, $Left, $Right)) { $lines.Add((New-Node $p $Tier.NodeR $NodeColor)) }
  } else {
    foreach ($p in @($Top, $Left, $Right)) { $lines.Add((New-Node $p $Tier.DotR $Tier.DotFill)) }
  }
  $lines.Add('</svg>')
  return ($lines -join "`n") + "`n"
}

# 组装 ico：ICONDIR + 每条 ICONDIRENTRY + PNG 数据（Vista 之后允许直接内嵌 PNG）。
function Write-Ico([string]$Path, [object[]]$Frames) {
  $ms = [IO.MemoryStream]::new()
  $bw = [IO.BinaryWriter]::new($ms)
  $bw.Write([uint16]0); $bw.Write([uint16]1); $bw.Write([uint16]$Frames.Count)
  $offset = 6 + 16 * $Frames.Count
  foreach ($f in $Frames) {
    $length = (Get-Item $f.Path).Length
    $dim = if ($f.Size -ge 256) { 0 } else { $f.Size }
    $bw.Write([byte]$dim); $bw.Write([byte]$dim)
    $bw.Write([byte]0); $bw.Write([byte]0)
    $bw.Write([uint16]1); $bw.Write([uint16]32)
    $bw.Write([uint32]$length); $bw.Write([uint32]$offset)
    $offset += $length
  }
  foreach ($f in $Frames) { $bw.Write([IO.File]::ReadAllBytes($f.Path)) }
  $bw.Flush()
  $bytes = $ms.ToArray()
  $bw.Dispose()
  if ($NoWrite) { Write-Host ('  dry run {0}: {1} bytes' -f (Split-Path $Path -Leaf), $bytes.Length); return }
  [IO.File]::WriteAllBytes($Path, $bytes)
  Write-Host ('  wrote {0} ({1} bytes)' -f (Split-Path $Path -Leaf), $bytes.Length)
}

New-Item -ItemType Directory -Force -Path $WorkDir | Out-Null
$sizes = @(16, 20, 24, 32, 40, 48, 64, 128, 256)

# 先按档位把 6 张 SVG 落盘，再逐尺寸栅格化。
$svg = @{}
foreach ($state in @('normal', 'partial', 'offline')) {
  foreach ($tierName in @('small', 'large')) {
    $path = Join-Path $WorkDir ('{0}-{1}.svg' -f $state, $tierName)
    Set-Content -Path $path -Value (New-Icon $state $tiers[$tierName]) -Encoding utf8
    $svg["$state/$tierName"] = $path
  }
}

function Render([string]$State, [int]$Size, [string]$Tier) {
  $tierName = if ($Tier) { $Tier } elseif ($Size -le 24) { 'small' } else { 'large' }
  $png = Join-Path $WorkDir ('{0}-{1}.png' -f $State, $Size)
  & $Resvg --width $Size --height $Size $svg["$State/$tierName"] $png
  if ($LASTEXITCODE -ne 0) { throw ('resvg 失败: {0} {1}px' -f $State, $Size) }
  [pscustomobject]@{ Size = $Size; Path = $png }
}

Write-Host '应用图标（launcher/exe/安装包）'
$appFrames = foreach ($size in $sizes) { Render 'normal' $size }
Write-Ico (Join-Path $root 'client\crates\launcher\assets\icon.ico') @($appFrames)

Write-Host '托盘三态（16/20/24/32，够覆盖 96/120/144/192 DPI）'
$traySizes = @(16, 20, 24, 32)
foreach ($state in @('normal', 'partial', 'offline')) {
  # 托盘一律用加粗档：这四个尺寸都在小图标区间，32px 也要保持同一个视觉重量。
  $frames = foreach ($size in $traySizes) { Render $state $size 'small' }
  Write-Ico (Join-Path $root ('client\crates\client\assets\tray-{0}.ico' -f $state)) @($frames)
}

# 前端与文档共用同一张 SVG：常规态、大档参数。
$markSvg = New-Icon 'normal' $tiers.large
foreach ($rel in @('client\frontend\public\icon.svg')) {
  $path = Join-Path $root $rel
  if ($NoWrite) { Write-Host ('  dry run {0}' -f $rel); continue }
  Set-Content -Path $path -Value $markSvg -Encoding utf8
  Write-Host ('  wrote {0}' -f $rel)
}
