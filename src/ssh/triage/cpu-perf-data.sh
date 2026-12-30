review_perf() {
    if ! command -v perf >/dev/null || ! perf --version >/dev/null 2>&1; then
        report_unavailable perf
    fi

    # A version check can succeed even when this account cannot sample.
    # Use the same event and unwinder on a fixed child only. Stream the
    # recording to the null device and keep the supervisor's review deadline.
    local diagnostic
    command -v head >/dev/null || fail 'CPU profile review requires head.'
    if diagnostic=$(
        (
            cd / && ulimit -c 0 &&
                exec perf record --no-buildid-cache "$@" --all-user --user-callchains \
                    -e cpu-clock:u -F "$frequency" --call-graph "$call_graph" -o - -- /bin/true
        ) 2>&1 >/dev/null | { head -c 4096; cat >/dev/null; }
    ); then
        return
    fi

    # Kernel warnings can precede a denial. Put the result before perf's
    # own text so it survives the client's short error preview.
    case "$diagnostic" in
        *"No permission"*|*"Permission denied"*|*"Operation not permitted"*|\
        *"Access to performance monitoring"*|*"perf_event_paranoid"*)
            printf '%s\n' 'The host denied perf recording for this SSH account. Ask the host administrator about CPU sampling access, then review again.' >&2
            ;;
        *)
            printf '%s\n' 'The perf recording check failed. Check support for cpu-clock:u and the selected call graph.' >&2
            ;;
    esac
    printf '%s\n' "$diagnostic" >&2
    exit 2
}

emit_perf_data() {
    local recording=$1 size digest
    size=$(wc -c < "$recording")
    digest=$(sha256sum < "$recording")
    printf 'w11term-perf-data-v1\t%s\t%s\n' "$size" "${digest%% *}"
    cat -- "$recording"
}
