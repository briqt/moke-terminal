moke_fallback() {
    command -v "$1" >/dev/null 2>&1 && return 1
    case "$(uname -s 2>/dev/null)" in
        Darwin) moke_binary=$(PATH=/opt/homebrew/bin:/usr/local/bin:/opt/local/bin command -v "$1");;
        Linux) moke_binary=$(PATH=/usr/local/bin command -v "$1");;
        *) return 1;;
    esac
}
