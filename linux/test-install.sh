#!/usr/bin/env bash
# Copyright (C) 2026 郑州墨客智能科技有限公司
# SPDX-License-Identifier: GPL-3.0-or-later
set -euo pipefail
export LC_ALL=C

# Use fresh root filesystems, with no mounts of user directories or sockets.
cd "$(dirname "$0")/.."
[[ $# == 3 && $1 =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[1-9][0-9]*)?$ && $2 == /* ]]
case "$3:$(docker info --format '{{.Architecture}}')" in
    arm64:aarch64|arm64:arm64) platform=linux/arm64 ;;
    x64:x86_64|x64:amd64) platform=linux/amd64 ;;
    *) echo "Use a native $3 container host" >&2; exit 2 ;;
esac
prefix="$2/moke-terminal-$1-linux-$3"
[[ -s $prefix.deb && -s $prefix.rpm ]]
container=
cleanup() {
    if [[ -n $container ]]; then docker rm -f "$container" >/dev/null; fi
}
trap cleanup EXIT
check() {
    local image=$1 format=$2
    container=$(docker create --init --platform "$platform" "$image" sleep 1500)
    docker cp "$prefix.$format" "$container:/tmp/moke-terminal.$format"
    docker cp linux/install-test.sh "$container:/tmp/install-test.sh"
    docker start "$container" >/dev/null
    timeout 900 docker exec "$container" bash /tmp/install-test.sh install "$format"
    docker network disconnect bridge "$container"
    timeout 130 docker exec "$container" bash /tmp/install-test.sh exercise "$format"
    cleanup
    container=
}
check ubuntu@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09 deb
check debian@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979 deb
check fedora@sha256:15da97ed9aa94dd3d92c3925eb89520f6c80e07ea7ee24cba848d1f8b6912b3e rpm
