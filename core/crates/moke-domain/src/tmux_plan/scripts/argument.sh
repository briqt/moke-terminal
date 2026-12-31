# Only NUL can delimit a hex argument. Map literal newlines to a non-hex
# byte first. The final dot keeps a truncated last argument from matching.
moke_has_arg() {
    moke_args=$(tr '\n\000' '!\n' && printf .) || return 1
    printf '%s' "$moke_args" | grep -Fqx -- "$1"
}
