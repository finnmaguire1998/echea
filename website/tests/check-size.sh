#!/usr/bin/env bash
# The built site may not be larger than this. Usage: tests/check-size.sh [folder]
set -euo pipefail
limit=3500000
site=${1:-"$(cd "$(dirname "$0")/.." && pwd)/dist"}
size=$(find "$site" -type f -exec cat {} + | wc -c | tr -d ' ')
echo "The site is $size bytes; the limit is $limit."
[ "$size" -le "$limit" ]
