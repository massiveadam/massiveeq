#!/usr/bin/env bash
set -euo pipefail

# Keep the macOS audio dependencies in the executable.
if [[ "${1:-}" == -S ]]; then
    exec cmake "$@" -DBUILD_SHARED_LIBS=OFF
fi
exec cmake "$@"
