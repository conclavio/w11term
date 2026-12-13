emit_health_scan() (
    status_row=$1
    shift
    # The sentinel keeps command substitution from stripping row terminators.
    framed=$(
        if "$@"; then
            printf c
        else
            printf p
        fi
    )
    case "$framed" in
        *c) status=complete ;;
        *) status=partial ;;
    esac

    rows=${framed%?}
    newline='
'
    case "$rows" in
        '') ;;
        *"$newline") printf '%s' "$rows" ;;
        *"$newline"*)
            printf '%s\n' "${rows%"$newline"*}"
            status=partial
            ;;
        *) status=partial ;;
    esac
    printf '%s\t%s\n' "$status_row" "$status"
)
