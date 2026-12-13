#!/bin/sh
# Print several file slices in one call, each line numbered, so an agent
# reads what it needs in one turn instead of one turn per slice.
#
#   sh tools/peek.sh path:start-end [path:start-end | path:line | path ...]
#
# `path:line` prints 20 lines from that line; a bare path prints the whole
# file. Each slice is headed `== path:start-end`.
set -u

[ $# -gt 0 ] || { echo "usage: sh tools/peek.sh path:start-end ..." >&2; exit 2; }

status=0
for spec in "$@"; do
	path=${spec%:*}
	range=${spec##*:}
	case "$range" in
	"" | *[!0-9-]* | "$spec") path=$spec start=1 end='$' ;;
	*-*) start=${range%-*} end=${range#*-} ;;
	*) start=$range end=$((range + 19)) ;;
	esac
	if [ ! -f "$path" ]; then
		echo "== $spec: no such file" >&2
		status=1
		continue
	fi
	echo "== $path:$start-$end"
	awk -v s="$start" -v e="$end" \
		'NR >= s && (e == "$" || NR <= e + 0) { printf "%6d  %s\n", NR, $0 }' "$path"
done
exit $status
