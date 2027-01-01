#!/usr/bin/env bash
# 构建 netbridge（Go：tailnet 节点、代理与 mosh 中继）的 Android AAR → app/libs/netbridge.aar（不入库）。
#
# 版本全部锁定：Go 优先取 go.mod 的 toolchain，缺省时取 go 行（本机版本不符即失败，不自动下载），
# gomobile/gobind 取 go.mod 的 tool 依赖；-trimpath 与空 buildid 使产物可复现。
# 依赖：上述 Go、Android NDK（scripts/ndk-version）、Android SDK（ANDROID_HOME）、Bash、Python 3 和 GNU coreutils。
# 用法：ANDROID_NDK_HOME=/path/to/ndk bash scripts/build-netbridge.sh
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
MODULE="$REPO_ROOT/netbridge"
OUT="$REPO_ROOT/app/libs/netbridge.aar"
WORK="$REPO_ROOT/build/netbridge"
VERIFY="$REPO_ROOT/scripts/verify-netbridge.sh"
NDK_VERSION=$(<"$REPO_ROOT/scripts/ndk-version")

# Reusing an already verified library needs no compiler or toolchain download.
if verified="$(bash "$VERIFY" check 2>/dev/null)"; then
  printf '%s\n' "$verified"
  exit 0
fi
inputs="$(bash "$VERIFY" fingerprint)"
want="$(sed -n 's/^toolchain //p' "$MODULE/go.mod")"
# Go 规范化会省略冗余 toolchain；此时 go 行是隐式建议，本脚本仍要求精确版本。
if [ -z "$want" ]; then
  version="$(sed -n 's/^go //p' "$MODULE/go.mod")"
  [ -z "$version" ] || want="go$version"
fi
have="$(GOTOOLCHAIN=local go env GOVERSION 2>/dev/null || true)"
[ -n "$want" ] && [ "$have" = "$want" ] || { echo "需要 $want，当前为 ${have:-未安装}"; exit 1; }

NDK="${ANDROID_NDK_HOME:-${ANDROID_NDK:-}}"
[ -n "$NDK" ] || NDK="${ANDROID_HOME:-$HOME/Android/Sdk}/ndk/$NDK_VERSION"
[ -d "$NDK" ] || { echo "找不到 NDK $NDK_VERSION，请设置 ANDROID_NDK_HOME"; exit 1; }
grep -Fxq "Pkg.Revision = $NDK_VERSION" "$NDK/source.properties" || { echo "NDK 版本不是 $NDK_VERSION：$NDK"; exit 1; }

# The stand-in below is found through PATH, which a colon would split.
case "$REPO_ROOT" in *:*) echo "仓库路径不能含冒号：$REPO_ROOT"; exit 1 ;; esac

export GOTOOLCHAIN=local GOWORK=off GOFLAGS="-trimpath -buildvcs=false -mod=readonly" CGO_ENABLED=1 ANDROID_NDK_HOME="$NDK"
# Every step reads the pinned local module cache only, whatever the machine is set to.
export GOPROXY=off GONOPROXY=none GOSUMDB=off GOVCS="*:off"
mkdir -p "$WORK/bin" "$(dirname "$OUT")/netbridge-artifacts"
STAGE="$(mktemp -d "$(dirname "$OUT")/netbridge-artifacts/aar.XXXXXXXX")"
LINK_DIR=""
complete=false
cleanup() {
  # Complete generations may already be the atomic publication target. Never
  # remove one on interruption after rename; incomplete ones are unpublished.
  if [ "$complete" = false ]; then rm -rf -- "$STAGE"; fi
  if [ -n "$LINK_DIR" ]; then rm -rf -- "$LINK_DIR"; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Audit the Android build graph and host binding tools from the pinned local module cache.
case "$(uname -s)" in
  Linux) host_tag=linux-x86_64 ;;
  Darwin) host_tag=darwin-x86_64 ;;
  *) echo "Unsupported NDK host" >&2; exit 1 ;;
esac
cc="$NDK/toolchains/llvm/prebuilt/$host_tag/bin/aarch64-linux-android30-clang"
[ -x "$cc" ] || { echo "Missing Android arm64 compiler: $cc" >&2; exit 1; }
(
  cd "$MODULE"
  format='{{with .Module}}{{if not .Main}}{{.Path}}{{"\t"}}{{.Version}}{{"\t"}}{{.Dir}}{{"\t"}}{{$.Dir}}{{end}}{{end}}'
  list_deps() {
    go list -deps -f "$format" "$@" || {
      echo 'Offline dependency enumeration failed. Populate the cache with: (cd netbridge && go mod download)' >&2
      return 1
    }
  }
  # The generated entry point also links the binding support.
  GOOS=android GOARCH=arm64 CC="$cc" list_deps golang.org/x/mobile/bind/java . > "$STAGE/linked.tsv"
  list_deps golang.org/x/mobile/cmd/gomobile golang.org/x/mobile/cmd/gobind > "$STAGE/tools.tsv"
)

cache_dir="$(cd "$MODULE" && go env GOMODCACHE)"
goroot="$(go env GOROOT)"
python3 -B "$REPO_ROOT/scripts/netbridge-licenses.py" "$STAGE" "$cache_dir" "$goroot" "$want"
rm "$STAGE/linked.tsv" "$STAGE/tools.tsv"

(cd "$MODULE" && GOBIN="$WORK/bin" go install golang.org/x/mobile/cmd/gomobile golang.org/x/mobile/cmd/gobind)

# gomobile builds in a temporary module and would let `go mod tidy` fill in its go.sum, reading
# several hundred files that no checksum here covers. Give it this module's own go.mod and
# go.sum instead. The build then fails on any input they do not lock, and needs no network.
real_go="$(command -v go)"
mkdir "$STAGE/bin"
{
  printf '#!/usr/bin/env bash\nset -euo pipefail\ngo=%q module=%q\n' "$real_go" "$MODULE"
  cat <<'SHIM'
[ "${1:-} ${2:-}" = 'mod tidy' ] || exec "$go" "$@"
path="$(sed -n 's/^module //p' "$module/go.mod")"
cp "$module/go.mod" "$module/go.sum" .
exec "$go" mod edit -module=gobind -replace="$path=$module" \
  -require="$path@v0.0.0-00010101000000-000000000000" go.mod
SHIM
} > "$STAGE/bin/go"
chmod +x "$STAGE/bin/go"

echo "==> gomobile bind（$want，NDK $NDK_VERSION，arm64，API 30）"
candidate="$STAGE/netbridge.aar"
(cd "$MODULE" && PATH="$STAGE/bin:$WORK/bin:$PATH" gomobile bind \
  -target=android/arm64 -androidapi=30 -javapkg=com.briqt.moke.go \
  -ldflags="-s -w -buildid=" -o "$candidate" .)
rm -f "${candidate%.aar}-sources.jar" "$STAGE/bin/go"
rmdir "$STAGE/bin"
python3 - "$candidate" "$STAGE/go.txt" <<'PY_ASSET'
import sys, zipfile
from pathlib import Path

with zipfile.ZipFile(sys.argv[1], "a") as aar:
    aar.writestr(zipfile.ZipInfo("assets/notices/go.txt"), Path(sys.argv[2]).read_bytes(), zipfile.ZIP_DEFLATED)
PY_ASSET
rm "$STAGE/go.txt"
bash "$VERIFY" record "$candidate" "$inputs"

# A single rename publishes the immutable AAR and its adjacent fingerprint as
# one generation. A failed/interrupted bind never removes the previous AAR.
complete=true
LINK_DIR="$(mktemp -d "$(dirname "$OUT")/.netbridge-publish.XXXXXXXX")"
ln -s "netbridge-artifacts/$(basename "$STAGE")/netbridge.aar" "$LINK_DIR/netbridge.aar"
mv -f -- "$LINK_DIR/netbridge.aar" "$OUT"
bash "$VERIFY" check
echo "==> 完成：$OUT（$(du -h "$candidate" | cut -f1)）"
