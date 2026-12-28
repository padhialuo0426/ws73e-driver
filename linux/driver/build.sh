#!/usr/bin/env bash
set -euo pipefail
module_dir=$(cd -- "$(dirname -- "$0")" && pwd)
exec make -C "$1" M="$module_dir" -j "$2" modules
