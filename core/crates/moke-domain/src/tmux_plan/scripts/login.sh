# Test argv[0] without invoking a login profile. Only "sh" is sure to be an
# applet of a multi-call shell, and it keeps other shells in sh mode. Without
# exec -a, the name would be the full path.
moke_can_login() {
    if [ -x /bin/bash ]; then
        BASH_ENV=/dev/null /bin/bash --noprofile --norc -c \
            'exec -a moke-capability /bin/bash --noprofile --norc -c '\''[ "$0" = moke-capability ]'\'''
    else
        BASH_ENV=/dev/null /bin/sh -c 'exec -a sh /bin/sh -c '\''[ "$0" = sh ]'\'''
    fi
}
moke_login() {
    moke_shell=${SHELL:-/bin/sh}
    if [ -x /bin/bash ]; then
        set -- /bin/bash --noprofile --norc
    else
        set -- /bin/sh
    fi
    BASH_ENV=/dev/null "$@" -c '
        if [ "$3" = x ]; then export BASH_ENV="$4"; else unset BASH_ENV; fi
        exec -a "$1" "$2"
    ' moke-login "-${moke_shell##*/}" "$moke_shell" "${BASH_ENV+x}" "${BASH_ENV-}"
}
