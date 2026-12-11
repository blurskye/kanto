#!/usr/bin/env bash
# Launch and dispose of one Windows GPU measurement instance. See WINDOWS_GPU_RUNBOOK.md.
set -euo pipefail
umask 077

: "${AWS_REGION:=us-east-1}"
: "${INSTANCE_TYPE:=g4dn.xlarge}"
: "${AMI_ID:?Set AMI_ID to the approved Windows Server 2022 AMI in AWS_REGION}"
: "${SUBNET_ID:?Set SUBNET_ID to a public subnet with outbound AWS endpoint access}"
: "${SECURITY_GROUP_ID:?Set SECURITY_GROUP_ID to the RDP security group in that VPC}"
: "${INSTANCE_PROFILE:?Set INSTANCE_PROFILE to the EC2 Systems Manager and kit S3 instance profile}"
: "${KEY_NAME:?Set KEY_NAME to an existing RSA EC2 key pair}"
: "${KEY_FILE:?Set KEY_FILE to the private RSA PEM used to decrypt the Administrator password}"
: "${KIT_S3_URI:?Set KIT_S3_URI to the verified kit ZIP already uploaded to private S3}"
: "${KIT_SHA256:?Set KIT_SHA256 to the published kit SHA-256}"
: "${RESULTS_S3_PREFIX:?Set RESULTS_S3_PREFIX to the private S3 results prefix}"
[[ $INSTANCE_TYPE == g4dn.xlarge || $INSTANCE_TYPE == g4ad.xlarge ]] ||
    { echo 'Use g4dn.xlarge or g4ad.xlarge.' >&2; exit 2; }
for uri in "$KIT_S3_URI" "$RESULTS_S3_PREFIX"; do
    [[ $uri =~ ^s3://[a-z0-9.-]+/[a-zA-Z0-9._/-]+$ ]] ||
        { echo "Invalid S3 URI: $uri" >&2; exit 2; }
done
[[ $KIT_SHA256 =~ ^[a-fA-F0-9]{64}$ && -r $KEY_FILE ]] ||
    { echo 'Need a valid SHA-256 and a readable RSA PEM.' >&2; exit 2; }
[[ -t 0 ]] || { echo 'Run in a terminal: you will open an interactive RDP/DCV session.' >&2; exit 2; }
command -v aws >/dev/null
command -v python3 >/dev/null
export AWS_REGION AWS_DEFAULT_REGION="$AWS_REGION" AWS_PAGER=""
export AWS_MAX_ATTEMPTS=3

run_id="kanto-gpu-$(python3 -c 'import uuid; print(uuid.uuid4().hex)')"
result_uri="${RESULTS_S3_PREFIX%/}/$run_id"
local_results="${OUTPUT_DIR:-$PWD/$run_id}"
scratch=$(mktemp -d)
instance_id=
launch_attempted=false

# Invoked by the EXIT trap.
# shellcheck disable=SC2329
cleanup() {
    local code=$?
    trap - EXIT
    if [[ $launch_attempted == true && -z $instance_id ]]; then
        instance_id=$(aws ec2 describe-instances \
            --filters "Name=client-token,Values=$run_id" \
            'Name=instance-state-name,Values=pending,running,stopping,stopped' \
            --query 'Reservations[].Instances[].InstanceId | [0]' --output text) || instance_id=
    fi
    if [[ $instance_id == i-* ]]; then
        echo "Terminating $instance_id in $AWS_REGION" >&2
        if ! aws ec2 terminate-instances --instance-ids "$instance_id" >/dev/null ||
           ! aws ec2 wait instance-terminated --instance-ids "$instance_id"; then
            printf 'Confirm termination: aws ec2 terminate-instances --region %q --instance-ids %q\n' \
                "$AWS_REGION" "$instance_id" >&2
            code=1
        fi
    fi
    rm -f "$scratch"/{bootstrap.xml,payload.json,stage.ps1,measure.ps1,password}
    rmdir "$scratch"
    exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

read -r ami_state ami_arch root_device < <(aws ec2 describe-images --image-ids "$AMI_ID" \
    --query 'Images[0].[State,Architecture,RootDeviceName]' --output text)
[[ $ami_state == available && $ami_arch == x86_64 && $root_device == /dev/* ]] ||
    { echo "An available x86_64 Windows AMI with an EBS root is required." >&2; exit 2; }
aws s3 ls "$KIT_S3_URI" >/dev/null
mkdir -p "$local_results"
out_key=${result_uri#s3://}
out_bucket=${out_key%%/*}
out_prefix=${out_key#*/}
in_key=${KIT_S3_URI#s3://}
in_bucket=${in_key%%/*}
in_key=${in_key#*/}
export out_bucket out_prefix in_bucket in_key KIT_SHA256

cat > "$scratch/bootstrap.xml" <<'BOOT'
<powershell>
$ErrorActionPreference = 'Stop'
# An independent cost limit, including if the controlling CLI loses its connection.
$action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\shutdown.exe" -Argument '/s /f /t 0'
$trigger = New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(90)
$settings = New-ScheduledTaskSettingsSet -StartWhenAvailable
Register-ScheduledTask -TaskName 'KantoGpuRentalDeadline' -Action $action -Trigger $trigger -Settings $settings -User 'SYSTEM' -RunLevel Highest -Force | Out-Null
$key = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\Terminal Services'
New-Item -Path $key -Force | Out-Null
New-ItemProperty -Path $key -Name bEnumerateHWBeforeSW -Value 1 -PropertyType DWord -Force | Out-Null
</powershell>
BOOT

cat > "$scratch/stage.ps1" <<'STAGE'
$ErrorActionPreference = 'Stop'
$root = 'C:\KantoGpu'
New-Item -ItemType Directory -Path $root -Force | Out-Null
$zip = Join-Path $root 'kit.zip'
Read-S3Object -Region $region -BucketName $inBucket -Key $inKey -File $zip | Out-Null
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $zip).Hash -ne $kitHash) {
    throw 'The Windows kit ZIP did not match the GitHub SHA-256.'
}
Expand-Archive -LiteralPath $zip -DestinationPath "$root\kit"
STAGE

cat > "$scratch/measure.ps1" <<'MEASURE'
$ErrorActionPreference = 'Stop'
$root = 'C:\KantoGpu'
$administrator = Get-LocalUser | Where-Object { $_.SID.Value -match '-500$' }
$userName = "$env:COMPUTERNAME\$($administrator.Name)"
if (-not (Get-Process explorer -IncludeUserName -ErrorAction SilentlyContinue |
          Where-Object { $_.UserName -eq $userName -and $_.SessionId -ne 0 })) {
    throw "No interactive Explorer desktop for $userName; sign in and leave the session unlocked."
}
$profile = Get-CimInstance Win32_UserProfile -Filter "SID='$($administrator.SID.Value)'"
if (-not $profile.LocalPath) { throw "No Windows profile for $userName" }
$runner = "$root\run-interactive.ps1"
@'
$ErrorActionPreference = 'Stop'
$result = Join-Path ([Environment]::GetFolderPath([Environment+SpecialFolder]::DesktopDirectory)) 'Kanto-GPU'
try {
    & powershell.exe -NoProfile -ExecutionPolicy Bypass -File 'C:\KantoGpu\kit\run-kanto-gpu-test.ps1' -OutputDirectory $result
    $LASTEXITCODE | Set-Content -LiteralPath 'C:\KantoGpu\exit.tmp' -Encoding ASCII
} catch {
    1 | Set-Content -LiteralPath 'C:\KantoGpu\exit.tmp' -Encoding ASCII
    throw
} finally {
    Move-Item -LiteralPath 'C:\KantoGpu\exit.tmp' -Destination 'C:\KantoGpu\exit.txt'
}
'@ | Set-Content -LiteralPath $runner -Encoding UTF8
$principal = New-ScheduledTaskPrincipal -UserId $userName -LogonType Interactive -RunLevel Highest
$action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument "-NoProfile -ExecutionPolicy Bypass -File $runner"
$settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Minutes 21)
Register-ScheduledTask -TaskName 'KantoGpuMeasure' -Action $action -Principal $principal -Settings $settings -Force | Out-Null
Start-ScheduledTask -TaskName 'KantoGpuMeasure'

$deadline = (Get-Date).AddMinutes(21)
while (-not (Test-Path -LiteralPath "$root\exit.txt")) {
    if ((Get-Date) -gt $deadline) { throw 'The interactive measuring task timed out.' }
    Start-Sleep -Seconds 3
}
$results = Join-Path $profile.LocalPath 'Desktop\Kanto-GPU'
foreach ($file in 'kanto-gpu-results.zip', 'kanto-gpu-summary.md') {
    $path = Join-Path $results $file
    if (Test-Path -LiteralPath $path) {
        Write-S3Object -Region $region -BucketName $outBucket -Key "$outPrefix/$file" -File $path | Out-Null
    } else {
        throw "The interactive measuring task did not generate $file."
    }
}
exit [int](Get-Content -LiteralPath "$root\exit.txt")
MEASURE

ssm_run() {
    local script=$1 timeout=$2 command_id state
    python3 - "$script" "$timeout" > "$scratch/payload.json" <<'PY'
import json
import os
from pathlib import Path
import sys

variables = {
    "region": "AWS_REGION",
    "kitHash": "KIT_SHA256",
    "inBucket": "in_bucket",
    "inKey": "in_key",
    "outBucket": "out_bucket",
    "outPrefix": "out_prefix",
}
prefix = ["$" + name + " = '" + os.environ[key].replace("'", "''") + "'"
          for name, key in variables.items()]
print(json.dumps({"commands": ["\n".join(prefix) + "\n" + Path(sys.argv[1]).read_text()],
                  "executionTimeout": [sys.argv[2]]}))
PY
    command_id=$(aws ssm send-command --instance-ids "$instance_id" \
        --document-name AWS-RunPowerShellScript --parameters "file://$scratch/payload.json" \
        --timeout-seconds 120 --query 'Command.CommandId' --output text) || return 1
    echo "SSM command $command_id for $instance_id"
    local deadline=$((SECONDS + timeout + 130))
    while ((SECONDS < deadline)); do
        state=$(aws ssm get-command-invocation --command-id "$command_id" --instance-id "$instance_id" \
            --query Status --output text 2>/dev/null) || state=Pending
        case $state in
            Success|Failed|Cancelled|TimedOut)
                aws ssm get-command-invocation --command-id "$command_id" --instance-id "$instance_id" \
                    --query '[Status,StandardOutputContent,StandardErrorContent]' --output text
                [[ $state == Success ]]
                return $?
                ;;
        esac
        sleep 5
    done
    echo "SSM command $command_id did not finish." >&2
    return 1
}

launch_attempted=true
instance_id=$(aws ec2 run-instances --image-id "$AMI_ID" --instance-type "$INSTANCE_TYPE" \
    --key-name "$KEY_NAME" --subnet-id "$SUBNET_ID" --security-group-ids "$SECURITY_GROUP_ID" \
    --associate-public-ip-address --iam-instance-profile "Name=$INSTANCE_PROFILE" \
    --instance-initiated-shutdown-behavior terminate --metadata-options HttpTokens=required \
    --block-device-mappings "DeviceName=$root_device,Ebs={DeleteOnTermination=true}" \
    --client-token "$run_id" --tag-specifications "ResourceType=instance,Tags=[{Key=Name,Value=$run_id}]" \
    --user-data "file://$scratch/bootstrap.xml" --query 'Instances[0].InstanceId' --output text)
[[ $instance_id == i-* ]]
echo "Started $instance_id ($INSTANCE_TYPE in $AWS_REGION)."
aws ec2 wait instance-status-ok --instance-ids "$instance_id"
address=$(aws ec2 describe-instances --instance-ids "$instance_id" \
    --query 'Reservations[0].Instances[0].PublicIpAddress' --output text)

ready=false
deadline=$((SECONDS + 360))
while ((SECONDS < deadline)); do
    ssm_status=$(aws ssm describe-instance-information --filters "Key=InstanceIds,Values=$instance_id" \
        --query 'InstanceInformationList[0].PingStatus' --output text)
    if [[ $ssm_status == Online ]]; then ready=true; break; fi
    sleep 5
done
[[ $ready == true ]] || { echo 'The SSM agent did not come online.' >&2; exit 1; }
deadline=$((SECONDS + 360))
while ((SECONDS < deadline)); do
    aws ec2 get-password-data --instance-id "$instance_id" --priv-launch-key "$KEY_FILE" \
        --query PasswordData --output text > "$scratch/password"
    if [[ -s $scratch/password && $(< "$scratch/password") != None ]] &&
       grep -q '[^[:space:]]' "$scratch/password"; then break; fi
    sleep 5
done
grep -q '[^[:space:]]' "$scratch/password" && [[ $(< "$scratch/password") != None ]] ||
    { echo 'Windows Administrator password was not generated.' >&2; exit 1; }

echo "RDP: $address (Administrator). Administrator password, printed to this terminal only:"
cat "$scratch/password" > /dev/tty
rm -f "$scratch/password"
echo 'Sign in while the kit stages. Leave the desktop unlocked and the viewer open.'
ssm_run "$scratch/stage.ps1" 420
read -r -p "After the NVIDIA/AMD driver and Media Foundation are ready, press Enter to start the kit: "
code=0
ssm_run "$scratch/measure.ps1" 1320 || code=1
aws s3 cp "$result_uri/kanto-gpu-results.zip" "$local_results/kanto-gpu-results.zip" || code=1
aws s3 cp "$result_uri/kanto-gpu-summary.md" "$local_results/kanto-gpu-summary.md" || code=1
echo "Results: $local_results and $result_uri"
exit "$code"
