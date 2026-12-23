$ErrorActionPreference = "Stop"
$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$ModelDir = Join-Path $Root "android-rust\models"
$Model = Join-Path $ModelDir "mnv3s_feat_fp16.onnx"
$Temporary = "$Model.download"
$ModelUrl = "https://huggingface.co/t9749/mobilenetv3-small-features-onnx/resolve/044b5f56cbeaad1be711b9b49d8dc6e62ca6a1d6/mnv3s_feat_fp16.onnx"
$Expected = "6808afe3c911792569f84cd40e958ab2d2e4f2c87cbd0bbefd0315a410c2ea8e"
New-Item -ItemType Directory -Force -Path $ModelDir | Out-Null
if (Test-Path -LiteralPath $Model) {
    $Actual = (Get-FileHash -LiteralPath $Model -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -eq $Expected) { return }
    Remove-Item -LiteralPath $Model -Force
}
try {
    Write-Host "[MetaClean] Downloading pinned MobileNetV3-Small visual model (3.06 MB)."
    Invoke-WebRequest -UseBasicParsing -Uri $ModelUrl -OutFile $Temporary
    $Actual = (Get-FileHash -LiteralPath $Temporary -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($Actual -ne $Expected) { throw "Vision model SHA-256 mismatch; refusing to compile it into MetaClean." }
    Move-Item -LiteralPath $Temporary -Destination $Model -Force
    Write-Host "[MetaClean] Offline vision model verified."
}
finally {
    if (Test-Path -LiteralPath $Temporary) { Remove-Item -LiteralPath $Temporary -Force -ErrorAction SilentlyContinue }
}
