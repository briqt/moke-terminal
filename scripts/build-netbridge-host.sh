#!/usr/bin/env bash
# Build a desktop network helper and its license notices from the pinned cache.
set -euo pipefail

case "${1:-}/${2:-}" in
  darwin/amd64|darwin/arm64|linux/amd64|linux/arm64|windows/amd64|windows/arm64) ;;
  *) echo "Usage: $0 {darwin|linux|windows} {amd64|arm64} [python]" >&2; exit 1 ;;
esac
[[ $# == 2 || $# == 3 ]] || { echo "Expected a target and at most one Python executable" >&2; exit 1; }
python="${3:-python3}"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root/netbridge"
export GOTOOLCHAIN=local GOWORK=off GOFLAGS="-trimpath -buildvcs=false -mod=readonly -tags=ts_omit_logtail"
export GOPROXY=off GONOPROXY=none GOSUMDB=off GOVCS="*:off"
export CGO_ENABLED=0 GOOS="$1" GOARCH="$2"
want="$(sed -n 's/^toolchain //p' go.mod)"
[[ -n "$want" ]] || want="$(sed -n 's/^go /go/p' go.mod)"
[[ -n "$want" && "$(go env GOVERSION)" == "$want" ]] || { echo "Expected $want" >&2; exit 1; }

out="$root/build/netbridge/$1-$2"
name=moke-netbridge
if [[ "$1" == windows ]]; then name+=.exe; fi
mkdir -p "$out"
stage="$(mktemp -d "$out/tmp.XXXXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
format='{{with .Module}}{{if not .Main}}{{.Path}}{{"\t"}}{{.Version}}{{"\t"}}{{.Dir}}{{"\t"}}{{$.Dir}}{{end}}{{end}}'
go list -deps -f "$format" ./cmd/moke-netbridge > "$stage/linked.tsv"
: > "$stage/tools.tsv"
"$python" -B "$root/scripts/netbridge-licenses.py" "$stage" "$(go env GOMODCACHE)" "$(go env GOROOT)" "$want"
go build -ldflags="-s -w -buildid=" -o "$stage/$name" ./cmd/moke-netbridge
mv "$stage/go.txt" "$stage/$name.licenses.txt"
mv "$stage/$name" "$stage/$name.licenses.txt" "$out/"
echo "Built $out/$name"
