param([string]$Icon, [string]$PackageRoot, [string]$MakePri, [hashtable]$Names = @{})

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$assets = (New-Item -ItemType Directory -Path (Join-Path $PackageRoot 'Assets')).FullName

function Write-Logo([string]$Name, [int]$Size) {
    $bitmap = [Drawing.Bitmap]::new($Size, $Size)
    try {
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.InterpolationMode = 'HighQualityBicubic'
            $graphics.PixelOffsetMode = 'HighQuality'
            $graphics.DrawImage($source, 0, 0, $Size, $Size)
        } finally {
            $graphics.Dispose()
        }
        $bitmap.Save((Join-Path $assets "$Name.png"), [Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $bitmap.Dispose()
    }
}

# Render from the same source as the desktop icon at each size. The shell can
# use an unplated variant on the taskbar without adding a colored square.
$source = [Drawing.Image]::FromFile($Icon)
try {
    foreach ($scale in 100, 125, 150, 200, 400) {
        $suffix = if ($scale -eq 100) { '' } else { ".scale-$scale" }
        Write-Logo "StoreLogo$suffix" ([Math]::Ceiling(50 * $scale / 100))
        Write-Logo "Square44x44Logo$suffix" (44 * $scale / 100)
        Write-Logo "Square150x150Logo$suffix" ([Math]::Ceiling(150 * $scale / 100))
    }
    foreach ($size in 16, 20, 24, 32, 40, 44, 48, 64, 96, 256) {
        Write-Logo "Square44x44Logo.targetsize-${size}_altform-unplated" $size
    }
} finally {
    $source.Dispose()
}

# Keep every scale in one package. The SDK default splits resources into
# separate packages intended for MSIX bundles.
$config = Join-Path (Split-Path $PackageRoot) 'priconfig.xml'
Invoke-PackageTool $MakePri @('createconfig', '/cf', $config, '/dq', 'en-US', '/pv', '10.0.0')
[xml]$xml = Get-Content -LiteralPath $config -Raw
$xml.resources.RemoveChild($xml.resources.packaging) | Out-Null
$xml.Save($config)
foreach ($lang in $Names.Keys) {
    $dir = New-Item -ItemType Directory -Path (Join-Path $PackageRoot "Strings/$lang") -Force
    [xml]$strings = '<root><data name="AppDisplayName" xml:space="preserve"><value /></data></root>'
    $strings.SelectSingleNode('/root/data/value').InnerText = $Names[$lang]
    $strings.Save((Join-Path $dir.FullName 'Resources.resw'))
}
$index = Join-Path $PackageRoot 'resources.pri'
Invoke-PackageTool $MakePri @('new', '/pr', $PackageRoot, '/cf', $config, '/of', $index)

# A successful pack alone does not prove the shell can resolve each icon.
$dump = Join-Path (Split-Path $PackageRoot) 'resources.xml'
Invoke-PackageTool $MakePri @('dump', '/if', $index, '/of', $dump)
[xml]$map = Get-Content -LiteralPath $dump -Raw
$indexed = $map.SelectNodes('//Candidate/Value').InnerText
foreach ($lang in $Names.Keys) {
    if ($Names[$lang] -notin $indexed) { throw "Missing $lang display name in PRI index." }
    # Ship the compiled strings in the PRI, excluding the build inputs.
    Remove-Item -LiteralPath (Join-Path $PackageRoot "Strings/$lang/Resources.resw")
}
foreach ($iconFile in Get-ChildItem -LiteralPath $assets -File) {
    if ("Assets\$($iconFile.Name)" -notin $indexed) { throw "Missing icon in PRI index: $($iconFile.Name)" }
}
