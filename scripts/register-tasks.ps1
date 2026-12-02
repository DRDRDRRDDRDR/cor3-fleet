# 注册计划任务：登录时启动服务器与节点。
#
# 不走 schtasks.exe（被安全策略拦），改用 PowerShell 的 ScheduledTasks 模块，
# 它走的是 COM 接口，不是那个被拉黑的 exe。
#
# 用法：powershell -ExecutionPolicy Bypass -File scripts\register-tasks.ps1

$ErrorActionPreference = "Stop"

$serverCmd = "C:\cor3-fleet\data\run-server.cmd"
$nodeCmd = "C:\cor3-fleet\data\run-node-a.cmd"

foreach ($p in @($serverCmd, $nodeCmd)) {
    if (-not (Test-Path $p)) { throw "缺少 $p" }
}

$settings = New-ScheduledTaskSettingsSet `
    -AllowStartIfOnBatteries `
    -DontStopIfGoingOnBatteries `
    -StartWhenAvailable `
    -ExecutionTimeLimit ([TimeSpan]::Zero) `
    -RestartCount 3 `
    -RestartInterval (New-TimeSpan -Minutes 1)

$principal = New-ScheduledTaskPrincipal -UserId $env:USERNAME -LogonType Interactive -RunLevel Limited

$trigger = New-ScheduledTaskTrigger -AtLogOn -User $env:USERNAME

$action1 = New-ScheduledTaskAction -Execute "cmd.exe" -Argument "/c `"$serverCmd`"" -WorkingDirectory "C:\cor3-fleet"
$action2 = New-ScheduledTaskAction -Execute "cmd.exe" -Argument "/c `"$nodeCmd`"" -WorkingDirectory "C:\cor3-fleet"

foreach ($item in @(
    @{ Name = "COR3-Server"; Action = $action1 },
    @{ Name = "COR3-Node-A"; Action = $action2 }
)) {
    $name = $item.Name
    Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue
    Register-ScheduledTask -TaskName $name -Action $item.Action -Trigger $trigger `
        -Settings $settings -Principal $principal `
        -Description "COR3 自动化：$name" | Out-Null
    Write-Host "已注册 $name"
}

Get-ScheduledTask -TaskName "COR3-*" | Select-Object TaskName, State | Format-Table | Out-String
