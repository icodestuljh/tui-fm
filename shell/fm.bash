#===tui-fm shell wrapper===
fm() {
    local tmp
    tmp=$(mktemp "${TMPDIR:-/tmp}/tuifm-cd.XXXXXX")
    TUIFM_CD_FILE="$tmp" tui-fm "$@"
    if [ -s "$tmp" ]; then
        local dir
        dir=$(cat "$tmp")
        if [ -d "$dir" ]; then
            cd "$dir" || true
        fi
    fi
    rm -f "$tmp"
}
#======
