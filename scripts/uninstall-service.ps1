param([string]$ServiceName = "cor3-node")
$ErrorActionPreference = "Continue"
Stop-Service $ServiceName -Force -ErrorAction SilentlyContinue
sc.exe delete $ServiceName
Write-Host "已删除 $ServiceName"
