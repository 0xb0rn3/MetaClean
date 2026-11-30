#!/data/data/com.termux/files/usr/bin/bash
set -u
APP_HOME="$HOME/.local/share/metaclean"
PREFIX="${PREFIX:-/data/data/com.termux/files/usr}"
PORT="${MCLEAN_PORT:-5000}"
URL="http://127.0.0.1:${PORT}"
PIDFILE="$HOME/.cache/metaclean/server.pid"
LOGFILE="$HOME/.cache/metaclean/server.log"
mkdir -p "$(dirname "$PIDFILE")"

is_running() {
  [ -f "$PIDFILE" ] || return 1
  local pid
  pid="$(cat "$PIDFILE" 2>/dev/null || true)"
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null
}

http_ready() {
  python -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=1).read(1)' "$URL" >/dev/null 2>&1
}

stop_server() {
  if is_running; then
    local pid
    pid="$(cat "$PIDFILE" 2>/dev/null || true)"
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 10); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 1
    done
  fi
  rm -f "$PIDFILE"
  command -v termux-wake-unlock >/dev/null 2>&1 && termux-wake-unlock >/dev/null 2>&1 || true
}

case "${1:-start}" in
  stop)
    stop_server
    echo "MetaClean stop signal sent."
    exit 0 ;;
  status)
    if http_ready; then
      echo "MetaClean is responding at $URL"
    else
      echo "MetaClean is not responding at $URL"
      exit 1
    fi
    exit 0 ;;
  logs) tail -n 100 -f "$LOGFILE"; exit 0 ;;
  restart) stop_server; sleep 1 ;;
  start|open) ;;
  -h|--help|help)
    echo "Usage: metaclean [start|stop|restart|status|logs|open]"
    echo "Environment: MCLEAN_PORT=5000 (default)"
    exit 0 ;;
  *)
    echo "Usage: metaclean [start|stop|restart|status|logs|open]"
    exit 2 ;;
esac

if [ ! -d "$APP_HOME" ]; then echo "MetaClean installation not found. Run setup.sh first."; exit 1; fi
if ! command -v python >/dev/null 2>&1; then
  echo "Python is missing. Run: pkg install python"
  exit 1
fi
if ! python -c 'import flask, werkzeug, waitress' >/dev/null 2>&1; then
  echo "Python web dependencies are missing. Run: metaclean-update"
  echo "Installer log: $HOME/.cache/metaclean/pip-install.log"
  exit 1
fi
# Reuse an already-responsive MetaClean instance rather than launching a
# second worker and colliding with its listening socket.
if ! http_ready; then
  if is_running; then
    echo "MetaClean PID $(cat "$PIDFILE") exists but HTTP is not responding."
    echo "Recent server log:"
    tail -n 50 "$LOGFILE" 2>/dev/null || true
    exit 1
  fi
  rm -f "$PIDFILE"
  cd "$APP_HOME" || exit 1
  nohup env MCLEAN_PORT="$PORT" GI_TYPELIB_PATH="${PREFIX}/lib/girepository-1.0${GI_TYPELIB_PATH:+:$GI_TYPELIB_PATH}" python app.py >>"$LOGFILE" 2>&1 </dev/null &
  SERVER_PID=$!
  echo "$SERVER_PID" > "$PIDFILE"
fi

READY=0
for _ in $(seq 1 20); do
  if http_ready; then READY=1; break; fi
  if ! is_running; then break; fi
  sleep 1
done
if [ "$READY" -ne 1 ]; then
  echo "MetaClean server failed to become ready at $URL."
  echo "Port may be occupied by another process. Try MCLEAN_PORT=5001 metaclean."
  echo "Recent server log:"
  tail -n 50 "$LOGFILE" 2>/dev/null || true
  exit 1
fi

echo "MetaClean is responding at $URL"
if [ "${1:-start}" = "open" ]; then
  command -v termux-open-url >/dev/null 2>&1 && termux-open-url "$URL" || echo "Open $URL in your browser."
else
  command -v termux-open-url >/dev/null 2>&1 && termux-open-url "$URL" >/dev/null 2>&1 || true
fi
