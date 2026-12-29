$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $repoRoot

$llvmBin = "C:\Program Files\LLVM\bin"
$cmakeBin = "C:\Program Files\CMake\bin"
$vswhere = Join-Path ${env:ProgramFiles(x86)} "Microsoft Visual Studio\Installer\vswhere.exe"
$ninjaCommand = Get-Command "ninja.exe" -ErrorAction SilentlyContinue
if (-not $ninjaCommand) {
    $wingetPackages = Join-Path $env:LOCALAPPDATA "Microsoft\WinGet\Packages"
    $ninjaCommand = Get-ChildItem $wingetPackages -Directory -Filter "Ninja-build.Ninja*" `
        -ErrorAction SilentlyContinue |
        ForEach-Object { Get-ChildItem $_.FullName -File -Filter "ninja.exe" -Recurse } |
        Select-Object -First 1
}
if (-not (Test-Path (Join-Path $llvmBin "clang.exe") -PathType Leaf)) {
    throw "LLVM clang was not found in $llvmBin"
}
if (-not (Test-Path (Join-Path $cmakeBin "cmake.exe") -PathType Leaf)) {
    throw "CMake was not found in $cmakeBin"
}
if (-not $ninjaCommand) {
    throw "Ninja was not found on PATH or in the WinGet package directory."
}
$ninjaPath = if ($ninjaCommand -is [System.IO.FileInfo]) {
    $ninjaCommand.FullName
} else {
    $ninjaCommand.Source
}
if (-not (Test-Path $vswhere -PathType Leaf)) {
    throw "Visual Studio Installer vswhere.exe was not found: $vswhere"
}

$vcvars = & $vswhere -latest -products "*" `
    -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
    -find "VC\Auxiliary\Build\vcvars64.bat" |
    Select-Object -First 1
if (-not $vcvars -or -not (Test-Path $vcvars -PathType Leaf)) {
    throw "Visual Studio C++ Build Tools (vcvars64.bat) were not found."
}

$env:LIBCLANG_PATH = $llvmBin
$env:CMAKE_GENERATOR = "Ninja"
$env:PATH = "$llvmBin;$cmakeBin;$([System.IO.Path]::GetDirectoryName($ninjaPath));$env:PATH"
$vulkanSdk = $env:VULKAN_SDK
$vulkanSdkAvailable = $vulkanSdk -and
    (Test-Path (Join-Path $vulkanSdk "Include\vulkan\vulkan.hpp") -PathType Leaf) -and
    (Test-Path (Join-Path $vulkanSdk "Lib\vulkan-1.lib") -PathType Leaf) -and
    (Test-Path (Join-Path $vulkanSdk "Bin\glslc.exe") -PathType Leaf)
if (-not $vulkanSdkAvailable) {
    $vulkanSdk = Get-ChildItem "C:\VulkanSDK" -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending |
        Where-Object {
            (Test-Path (Join-Path $_.FullName "Include\vulkan\vulkan.hpp") -PathType Leaf) -and
            (Test-Path (Join-Path $_.FullName "Lib\vulkan-1.lib") -PathType Leaf) -and
            (Test-Path (Join-Path $_.FullName "Bin\glslc.exe") -PathType Leaf)
        } |
        Select-Object -First 1 -ExpandProperty FullName
}
if ($vulkanSdk) {
    $env:VULKAN_SDK = $vulkanSdk
    $cargoBuild = "cargo build --release --workspace --no-default-features --features vulkan"
    Write-Host "Building with the Vulkan llama.cpp backend from $vulkanSdk"
} else {
    $cargoBuild = "cargo build --release --workspace"
    Write-Warning "Vulkan SDK not found; building the CPU-only fallback."
}
$targetRoot = if ($env:CARGO_TARGET_DIR) {
    [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR, $repoRoot)
} elseif ($vulkanSdk) {
    Join-Path ([System.IO.Path]::GetPathRoot($repoRoot)) "neural-core-target"
} else {
    Join-Path $repoRoot "target"
}
$env:CARGO_TARGET_DIR = $targetRoot
$buildCommand = 'call "{0}" >nul && cd /d "{1}" && {2}' -f $vcvars, $repoRoot, $cargoBuild
& $env:ComSpec /d /s /c $buildCommand
if ($LASTEXITCODE -ne 0) {
    throw "Release build failed with exit code $LASTEXITCODE"
}

$executable = Join-Path $targetRoot "release\neural-core.exe"
$readme = Join-Path $repoRoot "README.md"
$config = Join-Path $repoRoot "config.toml"
$icon = Get-ChildItem (Join-Path $targetRoot "release\build") `
    -File -Filter "neural-core.ico" -Recurse |
    Sort-Object LastWriteTime -Descending |
    Select-Object -First 1

if (-not (Test-Path $executable -PathType Leaf)) {
    throw "Release executable was not produced: $executable"
}
if (-not $icon) {
    throw "Generated application icon was not found in the release build output."
}

$distribution = Join-Path $repoRoot "dist\NEURAL_CORE"
New-Item -ItemType Directory -Path $distribution -Force | Out-Null
Copy-Item $executable (Join-Path $distribution "NEURAL_CORE.exe") -Force
Copy-Item $executable (Join-Path $distribution "neural-core.exe") -Force
Copy-Item $readme (Join-Path $distribution "README.md") -Force
Copy-Item $config (Join-Path $distribution "config.toml") -Force
Copy-Item $icon.FullName (Join-Path $distribution "neural-core.ico") -Force

Write-Host "Packaged NEURAL CORE executables, config, README, and icon to $distribution (existing models were preserved)"
