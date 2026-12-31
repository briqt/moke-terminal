moke_attach_failure() {
    printf '\n[moke-terminal] tmux attach failed; the following terminal is an ordinary shell.\n' || exit 1
    moke_restore_locale
    if moke_can_login >/dev/null 2>&1; then
        moke_login
        exit "$?"
    fi
    exec "${SHELL:-/bin/sh}" -l
}
