# Downloads that are tried again when what stopped them may pass (docs/ci.md,
# "Downloads"). Sourced, by bash 3.2 (macOS's) and later:
#
#     . scripts/download.sh
#     download <url> <file> [<curl option>...]
#     download_git <git argument>...      # a `git fetch`
#
# Tried again: the answers 408, 429 and 5xx, a host that is not found or not
# reached, and a transfer that breaks off or stands still. Not tried again:
# every other answer (404), a certificate that does not check, a file that
# cannot be written. The waits grow, and are as long as the server asks for
# (`Retry-After`) where that is longer; all waits of one script together
# have a limit, and a server that asks for more than is left of it is not
# asked again.
#
# Whoever calls this checks the SHA-256 of what came: a file with other
# contents than the pinned ones is an answer, and is not asked for again.
#
# curl's own --retry is not enough. It asks again after 429 and 5xx only if
# curl ends with 22, and curl 8.7.1, macOS's, ends with 56 when the answer
# came over HTTP/2 (as it does for a file over --max-filesize, where other
# versions end with 63). It does not count a transfer that broke off. And
# --retry-all-errors asks again after a 404 too.

# The waits before the second to the last try, and the most one script
# waits in all, in seconds.
download_waits="5 10 20 40 80"
download_patience=600
download_waited=0

# download_asked < <header lines>: the seconds the last answer in them asks
# to wait (`Retry-After`, a number or a date), or nothing.
download_asked() {
  local asked at
  asked="$(tr -d '\r' | awk '
    tolower($0) ~ /^http\// { asked = "" }
    tolower($0) ~ /^retry-after:/ { asked = $0; sub(/^[^:]*:[ \t]*/, "", asked) }
    END { print asked }')"
  case "$asked" in
    *GMT)
      # BSD's date (macOS), then GNU's.
      at="$(LC_ALL=C date -j -u -f '%a, %d %b %Y %H:%M:%S GMT' "$asked" +%s 2>/dev/null ||
        LC_ALL=C date -u -d "$asked" +%s 2>/dev/null)" || return 0
      asked=$((at - $(date +%s))) ;;
  esac
  if [[ "$asked" =~ ^[0-9]{1,9}$ ]]; then echo $((10#$asked)); fi
}

# download_wait <try> <seconds asked for, or nothing> <what went wrong>:
# waits before the next try, or fails if there is none.
download_wait() {
  local wait
  wait="$(echo "$download_waits" | cut -d ' ' -f "$1")"
  if [ -z "$wait" ]; then
    echo "error: $3: given up after $1 tries" >&2
    return 1
  fi
  if [ -n "$2" ] && [ "$2" -gt "$wait" ]; then wait="$2"; fi
  if [ $((download_waited + wait)) -gt "$download_patience" ]; then
    echo "error: $3: given up after try $1, the next would be in $wait s" \
      "($download_waited s waited so far, $download_patience s at most)" >&2
    return 1
  fi
  echo "$3: trying again in $wait s" >&2
  sleep "$wait"
  download_waited=$((download_waited + wait))
}

# download <url> <file> [<curl option>...]: <file> is there afterwards only
# if curl got all of it.
download() {
  local url="$1" file="$2" headers said code status why try=1
  shift 2
  headers="$(mktemp)" || return 1
  while :; do
    rm -f "$file"
    : > "$headers"
    status=0
    said="$(curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
      --connect-timeout 30 --speed-limit 1000 --speed-time 60 "$@" \
      --dump-header "$headers" --write-out '%{http_code} %{errormsg}' --output "$file" "$url")" || status=$?
    if [ "$status" = 0 ]; then
      rm -f "$headers"
      return 0
    fi
    # The code of the answer decides, not how curl ended: see above.
    why=
    code="${said%% *}"
    case "$code" in
      408|429|5??) why="$url answered $code" ;;
      4??) ;;
      *)
        # No answer, or one that broke off. The name or the host not found
        # (5, 6, 7), the transfer broken off (16, 18, 52, 55, 56, 92) or too
        # slow (28), the TLS connection not made (35; a certificate that
        # does not check is 60). A file that is too large is none of them.
        case "$status $said" in
          *"aximum "*"file size"*) ;;
          [567]\ *|16\ *|18\ *|28\ *|35\ *|52\ *|55\ *|56\ *|92\ *)
            why="$url did not come (curl: $status)" ;;
        esac ;;
    esac
    if [ -z "$why" ] || ! download_wait "$try" "$(download_asked < "$headers")" "$why"; then
      rm -f "$headers" "$file"
      return 1
    fi
    try=$((try + 1))
  done
}

# download_git <git argument>...: git, tried again in the same way. git says
# what went wrong only in words; what the server asked for is in its trace
# of the headers.
download_git() {
  local said trace status code why try=1
  said="$(mktemp)" || return 1
  trace="$(mktemp)" || return 1
  while :; do
    : > "$trace"
    status=0
    LC_ALL=C GIT_HTTP_LOW_SPEED_LIMIT=1000 GIT_HTTP_LOW_SPEED_TIME=60 \
      GIT_TRACE_CURL="$trace" GIT_TRACE_CURL_NO_DATA=1 git "$@" 2> "$said" || status=$?
    cat "$said" >&2
    [ "$status" != 0 ] || break
    why=
    code="$(sed -n 's/.*returned error: \([0-9][0-9][0-9]\).*/\1/p' "$said" | tail -n 1)"
    case "$code" in
      408|429|5??) why="git: the server answered $code" ;;
      '')
        if grep -qiE "could not resolve|failed to connect|(could not|couldn't) connect|connection (refused|reset|timed out|died)|timed out|too slow|(recv|send) failure|empty reply|SSL_(connect|read|ERROR_SYSCALL)|curl (16|18|28|52|55|56|92) |early EOF|unexpected disconnect|hung up unexpectedly" "$said"; then
          why="git: the transfer broke off, or did not start"
        fi ;;
    esac
    if [ -z "$why" ] ||
      ! download_wait "$try" "$(sed -n 's/.*<= Recv header: //p' "$trace" | download_asked)" "$why"; then
      break
    fi
    try=$((try + 1))
  done
  rm -f "$said" "$trace"
  return "$status"
}
