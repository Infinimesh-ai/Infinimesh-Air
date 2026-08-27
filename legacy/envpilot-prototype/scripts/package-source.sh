#!/usr/bin/env bash
set -euo pipefail

script_directory=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
project_root=$(cd -- "$script_directory/.." && pwd)
output_path=${1:-"$project_root/dist/envpilot-source.tgz"}

if [[ "$output_path" != /* ]]; then
  output_path="$PWD/$output_path"
fi

mkdir -p -- "$(dirname -- "$output_path")"

exclude_args=(
  --exclude='./.git'
  --exclude='./node_modules'
  --exclude='*/node_modules'
  --exclude='./dist'
  --exclude='*/dist'
  --exclude='./.envpilot-data'
  --exclude='*/.envpilot-data'
  --exclude='./.envpilot-agent.json'
  --exclude='./.DS_Store'
  --exclude='*/.DS_Store'
  --exclude='./._*'
  --exclude='*/._*'
  --exclude='*.log'
)

if [[ "$output_path" == "$project_root/"* ]]; then
  exclude_args+=(--exclude="./${output_path#"$project_root/"}")
fi

COPYFILE_DISABLE=1 tar --no-xattrs -C "$project_root" -czf "$output_path" "${exclude_args[@]}" .
printf '%s\n' "$output_path"
