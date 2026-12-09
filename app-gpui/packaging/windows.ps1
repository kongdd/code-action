$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
New-Item -ItemType Directory -Force dist | Out-Null
$binary = 'target/release/code-action-gpui.exe'
if (!(Test-Path $binary)) { throw 'Release executable not found' }
$nsis = Join-Path ${env:ProgramFiles(x86)} 'NSIS\makensis.exe'
if (!(Test-Path $nsis)) { $nsis = (Get-Command makensis -ErrorAction Stop).Source }
& $nsis /V2 packaging/windows.nsi
if ($LASTEXITCODE -ne 0) { throw "NSIS failed: $LASTEXITCODE" }
$installer = 'dist/code-action-gpui-windows-x64-setup.exe'
if (!(Test-Path $installer)) { throw 'Installer missing' }
Compress-Archive -Path $binary -DestinationPath dist/code-action-gpui-windows-x64-portable.zip -Force
# Install and uninstall without launching the GUI, validating installer behavior.
$install = Join-Path $env:RUNNER_TEMP 'CodeActionAcceptance'
$process = Start-Process -FilePath (Resolve-Path $installer).Path -ArgumentList "/S /D=$install" -Wait -PassThru
if ($process.ExitCode -ne 0 -or !(Test-Path "$install\code-action-gpui.exe")) { throw 'Silent install failed' }
$process = Start-Process -FilePath "$install\uninstall.exe" -ArgumentList "/S _?=$install" -Wait -PassThru
if ($process.ExitCode -ne 0 -or (Test-Path "$install\code-action-gpui.exe")) { throw 'Silent uninstall failed' }
