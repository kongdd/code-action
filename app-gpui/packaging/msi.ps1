$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
$version = ((Get-Content Cargo.toml | Select-String '^version = "([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value)
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "Invalid MSI version: $version" }
$wixBin = if ($env:WIX) { Join-Path $env:WIX 'bin' } else { Join-Path ${env:ProgramFiles(x86)} 'WiX Toolset v3.14\bin' }
$candle = Join-Path $wixBin 'candle.exe'
$light = Join-Path $wixBin 'light.exe'
if (!(Test-Path $candle)) { $candle = (Get-Command candle.exe -ErrorAction Stop).Source }
if (!(Test-Path $light)) { $light = (Get-Command light.exe -ErrorAction Stop).Source }
New-Item -ItemType Directory -Force dist | Out-Null
& $candle -nologo -arch x64 "-dVersion=$version" -out target/gpui.wixobj packaging/windows.wxs
if ($LASTEXITCODE -ne 0) { throw "WiX candle failed: $LASTEXITCODE" }
& $light -nologo -out dist/code-action-gpui-windows-x64.msi target/gpui.wixobj
if ($LASTEXITCODE -ne 0) { throw "WiX light failed: $LASTEXITCODE" }
$msi = (Resolve-Path dist/code-action-gpui-windows-x64.msi).Path
$install = Join-Path $env:RUNNER_TEMP 'CodeActionMsiAcceptance'
$proc = Start-Process msiexec.exe -ArgumentList "/i `"$msi`" /qn /norestart INSTALLFOLDER=`"$install`"" -Wait -PassThru
if ($proc.ExitCode -ne 0 -or !(Test-Path "$install\code-action-gpui.exe")) { throw "MSI install failed: $($proc.ExitCode)" }
$proc = Start-Process msiexec.exe -ArgumentList "/x `"$msi`" /qn /norestart" -Wait -PassThru
if ($proc.ExitCode -ne 0 -or (Test-Path "$install\code-action-gpui.exe")) { throw "MSI uninstall failed: $($proc.ExitCode)" }
