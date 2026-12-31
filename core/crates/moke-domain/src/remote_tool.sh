moke_fallback() {
    command -v "$1" >/dev/null 2>&1 && return 1
    moke_tool=$1
    case "$(uname -s 2>/dev/null)" in
        Darwin) set -- /opt/homebrew/bin /usr/local/bin /opt/local/bin;;
        Linux) set -- /usr/local/bin;;
        *) return 1;;
    esac
    for moke_dir do
        if [ -f "$moke_dir/$moke_tool" ] && [ -x "$moke_dir/$moke_tool" ]; then
            moke_binary=$moke_dir/$moke_tool
            return 0
        fi
    done
    return 1
}
