# 每小时采样一次六账号状态，写进 data/observe.log。
#
# ## 为什么要独立脚本而不是塞进服务器
#
# 观测的目的就是「在没有人工干预的情况下观察系统」，
# 所以采样器必须和被观测系统解耦。塞进服务器的话，
# 服务器挂了采样也停 —— 那正好丢掉最需要看的那一段。
#
# ## 怎么用
#
#   powershell -NoProfile -ExecutionPolicy Bypass -File scripts/observe-hourly.ps1
#
# 前台跑会占住窗口 6 小时。无人值守时用独立进程启动：
#
#   Start-Process cmd.exe -ArgumentList '/c',
#     'powershell -NoProfile -WindowStyle Hidden -File scripts\observe-hourly.ps1'
#
# ## 读什么
#
# 全部读 `/api/admin/overview`，不碰页面。理由：
# 观测期间不做任何操作，只观察。读 API 不产生游戏侧副作用。
#
# ## 进度从哪来（踩过三次才找对）
#
# 第一版读 `lastStatus.raw`        → 字段名错了，六个号全空
# 第二版读 `statusRaw` 的 `[n/m]`   → 大部分号有，seq3 读不到
# 第三版读 `statusRaw` 的 JSON 字段 → 六个号全对
#
# `statusRaw` 本身就是 JSON，里面有独立的 `progress` / `total`：
#
#   {"credits":33090,"renown":11.083,"progress":"25","total":"300",...}
#
# 而 `[n/m]` 只是「界面上恰好显示出来」的那部分 ——
# 停在别的界面（比如市场）时那行文字就不在，进度就读不到。
#
# 所以结构化字段是主来源，`[n/m]` 是兜底。

$ErrorActionPreference = 'Continue'

$Base = if ($env:COR3_OBSERVE_BASE) { $env:COR3_OBSERVE_BASE } else { 'http://127.0.0.1:27070' }

# 令牌来源，按优先级：
#   1. 环境变量 COR3_ADMIN_TOKEN
#   2. 本地文件 data/admin-token.txt（被 .gitignore 忽略，不进仓库）
#
# **为什么不写死在脚本里**：这个脚本进仓库，而仓库不能有密钥。
# 而无人值守启动时（`cmd /c`）不继承交互式 shell 的环境变量，
# 所以需要一条「本地文件」的退路。
$Token = $env:COR3_ADMIN_TOKEN
if (-not $Token) {
    $tokenFile = Join-Path (Split-Path -Parent $PSScriptRoot) 'data\admin-token.txt'
    if (Test-Path $tokenFile) {
        $Token = (Get-Content $tokenFile -Raw -Encoding UTF8).Trim()
    }
}
if (-not $Token) {
    Write-Error "没有管理令牌。设置环境变量 COR3_ADMIN_TOKEN，或写进 data\admin-token.txt"
    exit 1
}
$hdr = @{ 'Authorization' = "Bearer $Token" }

$Root = Split-Path -Parent $PSScriptRoot
$LogFile = Join-Path $Root 'data\observe.log'
$RunFile = Join-Path $Root 'data\observe-runs.log'

# 采样几小时，默认 6
$Hours = if ($env:COR3_OBSERVE_HOURS) { [int]$env:COR3_OBSERVE_HOURS } else { 6 }

function Sample {
    param([string]$Tag)
    $ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    try {
        $o = Invoke-RestMethod "$Base/api/admin/overview" -Headers $hdr -TimeoutSec 30
    } catch {
        # 服务器挂了必须记下来 —— 那是最重要的一份样本
        $line = "[$ts] $Tag  SERVER-DOWN: $($_.Exception.Message)"
        Add-Content -Path $LogFile -Value $line -Encoding UTF8
        Add-Content -Path $RunFile -Value $line -Encoding UTF8
        return
    }

    $parts = New-Object System.Collections.Generic.List[string]
    foreach ($a in ($o.accounts | Sort-Object alias)) {
        $prog = ''
        if ($a.statusRaw) {
            try {
                $st = $a.statusRaw | ConvertFrom-Json -ErrorAction Stop
                if ($st.progress -and $st.total) {
                    $prog = "$($st.progress)/$($st.total)"
                }
            } catch {
                # statusRaw 不是 JSON 时退回正则
            }
            if (-not $prog -and $a.statusRaw -match '\[(\d+)\s*/\s*(\d+)\]') {
                $prog = "$($Matches[1])/$($Matches[2])"
            }
        }
        $cr = if ($a.credits) { $a.credits } else { 0 }
        if ($prog) {
            $parts.Add(("{0} {1} prog={2} cr={3}" -f $a.alias, $a.state, $prog, $cr))
        } else {
            # 读不到进度要明确标 ? 而不是省掉 ——
            # 省掉的话，事后看日志分不清「进度是 0」和「没读到」。
            $parts.Add(("{0} {1} prog=? cr={2}" -f $a.alias, $a.state, $cr))
        }
    }

    $queued = @($o.tasks | Where-Object { $_.state -eq 'queued' }).Count
    $running = @($o.tasks | Where-Object { $_.state -eq 'running' }).Count
    $blocked = @($o.accounts | Where-Object { $_.state -eq 'blocked' }).Count
    $planner = if ($o.planner.budget) { "$($o.planner.budget.used)/$($o.planner.budget.limit)" } else { '?' }
    $paused = if ($o.paused) { 'PAUSED' } else { '' }

    $line = "[$ts] $Tag  " + ($parts -join ' | ') +
            "  || queued=$queued running=$running blocked=$blocked planner=$planner $paused"
    Add-Content -Path $LogFile -Value $line -Encoding UTF8
    Add-Content -Path $RunFile -Value $line -Encoding UTF8
}

for ($h = 1; $h -le $Hours; $h++) {
    Sample -Tag "H$h"
    if ($h -lt $Hours) { Start-Sleep -Seconds 3600 }
}
