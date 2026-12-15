# w11term-login-shell-v1
exec 2>/dev/null
export LC_ALL=C PATH=/usr/bin:/bin
uid=$(id -u) || exit 1
case "$uid" in ""|*[!0-9]*) exit 1 ;; esac
record=$(getent passwd "$uid") || exit 1
case "$record" in *[[:cntrl:]]*) exit 1 ;; esac
set -f
IFS=:
# Only expanded characters participate in field splitting. Append the
# sentinel before expanding the record so even an empty shell is field 7.
record="$record:end"
set -- $record
[ "$#" -eq 8 ] && [ "$3" = "$uid" ] || exit 1
case "$7" in
    /bash|/*/bash) shell=bash ;;
    /zsh|/*/zsh) shell=zsh ;;
    /fish|/*/fish) shell=fish ;;
    *) shell=unsupported ;;
esac
printf 'w11term-login-shell-v1\t%s\n' "$shell"
