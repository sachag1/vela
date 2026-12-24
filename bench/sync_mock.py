"""A stand-in for the account service, for testing live sync without touching
the real one. Standard library only.

    python bench/sync_mock.py [port]          (default 8765)
    VELA_SYNC_SERVICE=http://127.0.0.1:8765   (dev-tools builds only)

It keeps ONE account in memory: every test sign-in lands on it, each with its
own session, so two Vela instances started with different data folders behave
like two devices of the same person. It speaks just enough of the auth, REST
and realtime (Phoenix websocket) protocols for what Vela uses, and follows the
rules of backend/schema.sql: conditional writes on `sync`, one row of open tabs
per device written only by that device, removed devices refused.

Extra endpoints for tests:
    GET  /mock/state    everything it holds
    POST /mock/seed     {"name": "...", "tabs": [...], "seen_ago": seconds}
                        adds a pretend device with open tabs
    POST /mock/document {"kind": "...", "data": ...}  a document as another
                        computer would have written it
    POST /mock/drop     closes every realtime connection (a network cut)
    POST /mock/down     {"seconds": n}  answers 503 to everything for a while
    POST /mock/reset    forgets everything (documents and history included,
                        and any /mock/refuse)
    POST /mock/close    {"session": "..."}  ends a session: its next renewal
                        is refused (VELA_MOCK_LIFE: seconds a token lasts)
    POST /mock/overtake {"kind": "open"}  another computer writes just before
                        the next write to that document, which is then stale
    POST /mock/refuse   {"kind": "open"|null}  every write to that kind of
                        document answers 400 (null lifts it)

It also holds the account's documents (open tabs, bookmarks, extensions: one
row per kind, written only if the date the writer saw is still the current
one), the history (rows keyed by address, written through push_history, wiped
by clear_history, read after a date) and sends the `doc` and `history` signals
the database triggers send.

Like the database, it refuses (413) a document whose data is 400000 bytes or
more, and takes any kind (`settings` included). In
push_history it ignores what is not an object, clamps `last` to the server's
clock and `visits` to 1..1000000, strips NUL characters from url and title,
and handles the rows in address order.
"""

import base64
import hashlib
import json
import os
import queue
import random
import struct
import sys
import threading
import time
import uuid
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

USER = os.environ.get("MOCK_USER", "11111111-2222-4333-8444-555555555555")  # (another account: MOCK_USER)
TOPIC = f"realtime:vela:{USER}"
LOCK = threading.RLock()

LIFE = int(os.environ.get("VELA_MOCK_LIFE", "3600"))  # how long an access token lasts, in seconds
renewals = {}  # session id -> how many times its token was renewed
tokens_told = 0  # renewed tokens given to the realtime link
sessions = {}  # session id -> {"refresh": str, "access": str}
tokens = {}  # access token -> session id
shared = None  # {"data":…, "updated_at":…, "device":…}
devices = {}  # id -> {"id","name","platform","session_id","created_at","last_seen","revoked_at"}
documents = {}  # kind -> {"kind","data","device","updated_at"}
history = {}  # url -> {"url","title","visits","last","device","updated_at"}
history_cleared = None  # date of the last "clear history"
refused_kind = None  # /mock/refuse: writes to this kind of document answer 400
last_stamp = 0.0
tabs = {}  # device id -> {"device_id","data","rev","updated_at"}
sockets = []  # (connection, lock, session id)
down_until = 0.0
visits = 0
writes = {}  # the successful writes of each kind of document
overtaken = None  # /mock/overtake: the next write to this kind of document comes second
requests = 0  # every request that is not a /mock/ control (the realtime link included)
hop = False  # /mock/hop: /hop pages redirect to a sign-in page
log = []
recent = []  # the last requests to /rest/ (method, path, kind, answer, time), for a failure dump
latency = {"max": 0.0, "rng": random.Random(0)}  # /mock/latency: each answer and each signal arrive late
orders = {}  # how often a write of one document followed a write of the other within 3 s ("open>sync", "sync>open")
last_write = {"name": None, "at": 0.0}
signals = queue.Queue()  # (ready time, frame): signals leave in order, each one late


def stamp():
    """A date that never repeats nor goes back: the cursors depend on it."""
    global last_stamp
    last_stamp = max(time.time(), last_stamp + 0.000002)
    return datetime.fromtimestamp(last_stamp, timezone.utc).isoformat(timespec="microseconds")


def now(ago=0):
    return (datetime.now(timezone.utc) - timedelta(seconds=ago)).isoformat(timespec="microseconds")


def session_reply(session):
    sessions[session]["access"] = access = f"access-{session}-{uuid.uuid4().hex[:8]}"
    sessions[session]["refresh"] = refresh = f"refresh-{session}-{uuid.uuid4().hex[:8]}"
    tokens[access] = session
    return {
        "access_token": access,
        "refresh_token": refresh,
        "expires_in": LIFE,
        "user": {"id": USER, "email": "", "app_metadata": {"provider": "test"}},
    }


def revoked(session):
    return any(device["session_id"] == session and device["revoked_at"] for device in devices.values())


def frame(text):
    data = text.encode()
    head = b"\x81"
    if len(data) < 126:
        head += bytes([len(data)])
    elif len(data) < 65536:
        head += bytes([126]) + struct.pack(">H", len(data))
    else:
        head += bytes([127]) + struct.pack(">Q", len(data))
    return head + data


def announce(change):
    """What the database triggers do: a small note to every listener of the
    account, never the data itself."""
    message = json.dumps({"topic": TOPIC, "event": "broadcast", "ref": None,
                          "payload": {"event": "change", "type": "broadcast", "payload": change}})
    with LOCK:
        log.append(change)
        if latency["max"] > 0:
            signals.put((time.time() + latency["rng"].uniform(0, latency["max"]), message))
            return
        deliver(message)


def deliver(message):
    with LOCK:
        for connection, lock, session in list(sockets):
            # (a removed device still listening hears this too: the right to
            # listen is checked when the channel is joined)
            try:
                with lock:
                    connection.sendall(frame(message))
            except OSError:
                pass


def late_signals():
    """Sends the delayed signals, in order, each at its time."""
    while True:
        ready, message = signals.get()
        time.sleep(max(0.0, ready - time.time()))
        deliver(message)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, code, body=None):
        data = b"" if body is None else json.dumps(body).encode()
        self.last_code = code
        self.emit(lambda: self.write_json(code, data))

    def write_json(self, code, data):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def emit(self, write):
        """Writes the answer now, or after the lock is released and a random
        delay when /mock/latency is on (the change is already made by then)."""
        if getattr(self, "later", None) is not None:
            self.later.append(write)
        else:
            write()

    def raw(self, code, kind, data, headers=None):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Accept-Ranges", "bytes")
        for name, value in (headers or {}).items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        length = int(self.headers.get("Content-Length") or 0)
        return json.loads(self.rfile.read(length) or b"{}") if length else {}

    def session(self):
        """The session behind the request's token, or None (answer sent)."""
        token = (self.headers.get("Authorization") or "").removeprefix("Bearer ")
        session = tokens.get(token)
        if session is None or sessions[session]["access"] != token:
            self.reply(401, {"message": "JWT expired"})
            return None
        return session

    def handle_one_request(self):
        try:
            super().handle_one_request()
        except (ConnectionError, OSError):
            self.close_connection = True

    def route(self, method):
        url = urlsplit(self.path)
        query = {key: values[0] for key, values in parse_qs(url.query).items()}
        path = url.path
        global requests
        if not path.startswith("/mock/"):
            requests += 1
        if time.time() < down_until and not path.startswith("/mock/"):
            self.body()
            return self.reply(503, {"message": "service unavailable"})
        if path == "/realtime/v1/websocket":
            return self.websocket()
        body = self.body() if method in ("POST", "PATCH") else {}
        slow = latency["max"] > 0 and path.startswith("/rest/")
        self.later = [] if slow else None
        if slow:
            time.sleep(latency["rng"].uniform(0, latency["max"]))  # the request on its way
        with LOCK:
            self.answer(method, path, query, body)
            if path.startswith("/rest/"):
                kind = body.get("kind") if isinstance(body, dict) else None
                recent.append({"at": round(time.time() % 1000, 2), "method": method, "path": path,
                               "kind": kind or query.get("kind"), "code": getattr(self, "last_code", None)})
                del recent[:-60]
                name = "sync" if path == "/rest/v1/sync" else ("open" if str(kind or query.get("kind")).removeprefix("eq.") == "open" else None)
                if name and method != "GET" and getattr(self, "last_code", 0) in (200, 201):
                    before = last_write["name"]
                    if before and before != name and time.time() - last_write["at"] < 3:
                        orders[before + ">" + name] = orders.get(before + ">" + name, 0) + 1
                    last_write.update(name=name, at=time.time())
        if slow:
            time.sleep(latency["rng"].uniform(0, latency["max"]))  # the answer on its way
            for write in self.later:
                write()
            self.later = None

    def answer(self, method, path, query, body):
        global shared, down_until, history_cleared, refused_kind, overtaken
        # ---- test controls ----
        if path == "/mock/state":
            return self.reply(200, {"sync": shared, "devices": list(devices.values()), "tabs": list(tabs.values()),
                                    "sessions": len(sessions), "listeners": len(sockets), "log": log[-40:],
                                    "documents": documents, "history": sorted(history.values(), key=lambda row: -row["last"]),
                                    "history_cleared": history_cleared, "requests": requests, "writes": writes,
                                    "renewals": renewals, "tokens_told": tokens_told,
                                    "recent": recent[-30:], "orders": orders})
        if path == "/mock/latency":
            latency["max"] = float(body.get("max", 0))
            latency["rng"] = random.Random(body.get("seed", 0))
            return self.reply(200, {})
        if path == "/mock/reset":
            shared = None
            documents.clear()
            history.clear()
            history_cleared = None
            refused_kind = None
            tabs.clear()
            return self.reply(200, {})
        if path == "/mock/close":
            # The session is over for good: no renewal, whatever the token.
            sessions[body["session"]]["refresh"] = None
            return self.reply(200, {})
        if path == "/mock/hop":
            global hop
            hop = bool(body.get("on"))
            return self.reply(200, {})
        if path == "/mock/fill":
            # a full account: N open tabs, M bookmarks, K history rows
            space = str(body.get("space", ""))
            documents["open"] = {"kind": "open", "device": "fill", "updated_at": stamp(),
                                 "data": [{"uid": (f"fill{n:05d}" if self.server.server_address[1] == 8766 else f"other{self.server.server_address[1]}-{n:05d}"), "space": space, "url": f"http://127.0.0.1:{self.server.server_address[1]}/page?fill-tab-{n}", "title": f"Tab {n}"}
                                          for n in range(int(body.get("tabs", 0)))]}
            documents["bookmarks"] = {"kind": "bookmarks", "device": "fill", "updated_at": stamp(),
                                      "data": [{"url": f"https://example.com/fill-bookmark-{n}", "title": f"Bookmark {n}"} for n in range(int(body.get("bookmarks", 0)))]}
            for n in range(int(body.get("history", 0))):
                url = f"https://example.com/fill-history-{n}"
                history[url] = {"url": url, "title": f"Row {n}", "visits": 1 + n % 5, "last": int(time.time()) - n, "device": "fill", "updated_at": stamp()}
            for kind in ("open", "bookmarks"):
                announce({"what": "doc", "kind": kind, "at": documents[kind]["updated_at"], "device": "fill"})
            announce({"what": "history", "device": "fill"})
            return self.reply(200, {})
        if path == "/mock/overtake":
            overtaken = body.get("kind")
            return self.reply(200, {})
        if path == "/mock/refuse":
            refused_kind = body.get("kind")
            return self.reply(200, {})
        if path == "/mock/seed":
            device = str(uuid.uuid4())
            seen = now(body.get("seen_ago", 0))
            devices[device] = {"id": device, "name": body.get("name", "Other"), "platform": "windows", "session_id": "seed",
                               "created_at": seen, "last_seen": seen, "revoked_at": None}
            rev = int(time.time() * 1000)
            tabs[device] = {"device_id": device, "data": {"v": 1, "tabs": body.get("tabs", []), "active": None}, "rev": rev, "updated_at": seen}
            announce({"what": "devices", "device": device})
            announce({"what": "tabs", "device": device, "rev": rev})
            return self.reply(200, {"device": device})
        if path == "/mock/document":
            kind = body.get("kind")
            documents[kind] = {"kind": kind, "data": body.get("data"), "device": "elsewhere", "updated_at": stamp()}
            announce({"what": "doc", "kind": kind, "at": documents[kind]["updated_at"], "device": "elsewhere"})
            return self.reply(200, {})
        if path == "/mock/drop":
            for connection, _, _ in list(sockets):
                try:
                    # (shutdown, not close: the thread reading it still holds it)
                    connection.shutdown(2)
                except OSError:
                    pass
            sockets.clear()
            return self.reply(200, {})
        if path == "/mock/down":
            down_until = time.time() + float(body.get("seconds", 5))
            return self.reply(200, {})

        # ---- a long page with a two-minute silent sound, to test "continue
        # here": its first visitor scrolls down and moves the sound forward by
        # script, the next ones get the page untouched ----
        if path == "/hop" and hop:
            self.send_response(302)
            self.send_header("Location", "/page?signin")
            self.send_header("Content-Length", "0")
            self.end_headers()
            return None
        if path in ("/page", "/hop"):
            global visits
            visits += 1
            move = "" if visits > 1 else (
                "<script>addEventListener('load',()=>setTimeout(()=>{scrollTo(0,(document.documentElement.scrollHeight-innerHeight)*0.6);"
                "document.querySelector('audio').currentTime=42},1500))</script>")
            page = ("<!doctype html><meta charset=utf-8><title>A long read</title><body style='font:16px sans-serif;background:#111;color:#ccc'>"
                    "<audio controls preload=auto src=/silence.wav></audio>"
                    + "".join(f"<p style='margin:40px'>Paragraph {n}</p>" for n in range(1, 201)) + move).encode()
            return self.raw(200, "text/html", page)
        if path == "/silence.wav":
            size = 8000 * 120
            sound = b"RIFF" + struct.pack("<I", 36 + size) + b"WAVEfmt " + struct.pack("<IHHIIHH", 16, 1, 1, 8000, 8000, 1, 8) + b"data" + struct.pack("<I", size) + b"\x80" * size
            span = (self.headers.get("Range") or "").removeprefix("bytes=")
            if span:
                first, _, last = span.partition("-")
                first, last = int(first or 0), min(int(last) if last else len(sound) - 1, len(sound) - 1)
                return self.raw(206, "audio/wav", sound[first:last + 1], {"Content-Range": f"bytes {first}-{last}/{len(sound)}"})
            return self.raw(200, "audio/wav", sound)

        # ---- auth ----
        if path == "/auth/v1/settings":
            return self.reply(200, {"external": {"google": False, "github": False, "email": False}})
        if path == "/auth/v1/signup":
            session = uuid.uuid4().hex[:12]
            sessions[session] = {}
            return self.reply(200, session_reply(session))
        if path == "/auth/v1/token":
            wanted = body.get("refresh_token")
            session = next((key for key, value in sessions.items() if value.get("refresh") == wanted), None)
            if session is None:
                return self.reply(400, {"error_description": "Invalid Refresh Token: Refresh Token Not Found"})
            renewals[session] = renewals.get(session, 0) + 1
            return self.reply(200, session_reply(session))

        session = self.session()
        if session is None:
            return None
        if path == "/auth/v1/logout":
            tokens.pop(sessions.pop(session).get("access"), None)
            return self.reply(204)

        # ---- functions ----
        if path == "/rest/v1/rpc/register_device":
            device, known = body["device"], devices.get(body["device"])
            if known and known["revoked_at"]:
                return self.reply(400, {"code": "P0001", "message": "device revoked"})
            if revoked(session):
                return self.reply(400, {"code": "P0001", "message": "device revoked"})
            if known is None:
                devices[device] = {"id": device, "name": body.get("device_name", ""), "platform": body.get("device_platform", ""),
                                   "session_id": session, "created_at": now(), "last_seen": now(), "revoked_at": None}
                announce({"what": "devices", "device": device})
            else:
                renamed = known["name"] != body.get("device_name", "")
                known.update(name=body.get("device_name", ""), session_id=session, last_seen=now())
                if renamed:
                    announce({"what": "devices", "device": device})
            return self.reply(204)
        if path == "/rest/v1/rpc/revoke_device":
            if revoked(session):
                return self.reply(400, {"message": "device revoked"})
            known = devices.get(body["device"])
            if known and not known["revoked_at"]:
                known["revoked_at"] = now()
                gone = tabs.pop(known["id"], None)
                # (the real service also closes the session: no more renewal)
                # The access token already handed out stays good until its
                # end, as on the real service: the policies are what stop it.
                closed = sessions.get(known["session_id"])
                if closed:
                    closed["refresh"] = None
                if gone:
                    announce({"what": "tabs", "device": known["id"], "gone": True})
                announce({"what": "devices", "device": known["id"]})
            return self.reply(204)
        if path == "/rest/v1/rpc/leave_device":
            known = devices.get(body["device"])
            if known and known["session_id"] == session:
                del devices[known["id"]]
                if tabs.pop(known["id"], None):
                    announce({"what": "tabs", "device": known["id"], "gone": True})
                announce({"what": "devices", "device": known["id"]})
            return self.reply(204)
        if path == "/rest/v1/rpc/push_history":
            if revoked(session):
                return self.reply(400, {"message": "not allowed"})
            device, done = str(body.get("device", ""))[:79], 0
            rows = body.get("rows")
            objects = [row for row in rows if isinstance(row, dict)][:500] if isinstance(rows, list) else []

            def number(value, default):
                # (a JSON number only: a bool or a string counts as missing)
                return value if isinstance(value, (int, float)) and not isinstance(value, bool) else default

            usable = []
            for row in objects:
                url = row.get("url")
                url = url.replace("\x00", "") if isinstance(url, str) else None
                if not url or len(url) >= 2000:
                    continue
                raw_last = number(row.get("last"), 0)
                if history_cleared and raw_last < datetime.fromisoformat(history_cleared).timestamp():
                    continue
                title = row.get("title")
                usable.append((url, title.replace("\x00", "")[:299] if isinstance(title, str) else "",
                               min(max(int(number(row.get("visits"), 1)), 1), 1000000),
                               int(min(max(raw_last, 0), time.time()))))
            # Same order as the database: by address.
            for url, title, visits, last in sorted(usable, key=lambda item: item[0].encode()):
                known = history.get(url)
                if known:
                    visits, last = max(visits, known["visits"]), max(last, known["last"])
                    title = title or known["title"]
                history[url] = {"url": url, "title": title, "visits": visits, "last": last, "device": device, "updated_at": stamp()}
                done += 1
            for url in [row["url"] for row in sorted(history.values(), key=lambda row: -row["last"])[5000:]]:
                del history[url]
            if done:
                announce({"what": "history", "device": device})
            return self.reply(200, done)
        if path == "/rest/v1/rpc/clear_history":
            if revoked(session):
                return self.reply(400, {"message": "not allowed"})
            # Like the real function: erases up to the click, never after "now".
            moment = time.time()
            if body.get("clicked_at"):
                try:
                    moment = min(moment, datetime.fromisoformat(body["clicked_at"]).timestamp())
                except ValueError:
                    pass
            for url in [u for u, row in history.items() if row["last"] <= int(moment)]:
                del history[url]
            history_cleared = datetime.fromtimestamp(moment, timezone.utc).isoformat(timespec="microseconds")
            announce({"what": "history", "device": str(body.get("device", ""))[:79]})
            return self.reply(200, history_cleared)
        if path == "/rest/v1/rpc/delete_account":
            documents.clear()
            history.clear()
            history_cleared = None
            shared = None
            devices.clear()
            tabs.clear()
            sessions.clear()
            tokens.clear()
            return self.reply(204)

        # (what the "not from a removed device" policies do: nothing visible)
        hidden = revoked(session)

        # ---- tables ----
        if path == "/rest/v1/devices" and method == "GET":
            return self.reply(200, [] if hidden else [
                {key: device[key] for key in ("id", "name", "platform", "last_seen", "revoked_at")} for device in devices.values()])
        if path == "/rest/v1/device_tabs":
            only = (query.get("device_id") or "").removeprefix("eq.")
            mine = next((device for device in devices.values() if device["session_id"] == session and not device["revoked_at"]), None)
            if method == "GET":
                return self.reply(200, [] if hidden else [row for row in tabs.values() if not only or row["device_id"] == only])
            if method == "POST":
                if mine is None or mine["id"] != body.get("device_id"):
                    return self.reply(403, {"code": "42501", "message": "new row violates row-level security policy"})
                rev = max(int(body["rev"]), tabs.get(mine["id"], {}).get("rev", 0))
                tabs[mine["id"]] = {"device_id": mine["id"], "data": body["data"], "rev": rev, "updated_at": now()}
                mine["last_seen"] = now()
                announce({"what": "tabs", "device": mine["id"], "rev": rev})
                return self.reply(201)
            if method == "DELETE":
                if mine and mine["id"] == only and tabs.pop(only, None):
                    announce({"what": "tabs", "device": only, "gone": True})
                return self.reply(204)
        if path == "/rest/v1/documents":
            kind = (query.get("kind") or "").removeprefix("eq.")
            if method == "GET":
                return self.reply(200, [] if hidden else [{"data": row["data"], "updated_at": row["updated_at"]}
                                                          for row in documents.values() if not kind or row["kind"] == kind])
            if hidden:
                return self.reply(403, {"code": "42501", "message": "new row violates row-level security policy"})
            if method == "POST":
                kind = body.get("kind")
            if kind is not None and kind == refused_kind:
                return self.reply(400, {"code": "23514", "message": "refused by /mock/refuse"})
            if len(json.dumps(body.get("data"), separators=(",", ":")).encode()) >= 400000:
                return self.reply(413, {"code": "23514", "message": "documents_size"})
            if kind is not None and kind == overtaken and kind in documents:
                overtaken = None
                documents[kind] = dict(documents[kind], device="elsewhere", updated_at=stamp())
                announce({"what": "doc", "kind": kind, "at": documents[kind]["updated_at"], "device": "elsewhere"})
            if method == "POST":
                if kind in documents:
                    return self.reply(409, {"code": "23505", "message": "duplicate key value"})
            elif kind not in documents or (query.get("updated_at") or "").removeprefix("eq.") != documents[kind]["updated_at"]:
                return self.reply(200, [])
            documents[kind] = {"kind": kind, "data": body.get("data"), "device": body.get("device", ""), "updated_at": stamp()}
            writes[kind] = writes.get(kind, 0) + 1
            announce({"what": "doc", "kind": kind, "at": documents[kind]["updated_at"], "device": documents[kind]["device"]})
            return self.reply(200 if method == "PATCH" else 201, [{"updated_at": documents[kind]["updated_at"]}])
        if path == "/rest/v1/history":
            after = (query.get("updated_at") or "").removeprefix("gt.")
            rows = sorted((row for row in history.values() if row["updated_at"] > after), key=lambda row: row["updated_at"])[:1000]
            return self.reply(200, [] if hidden else rows)
        if path == "/rest/v1/history_state":
            return self.reply(200, [] if hidden or history_cleared is None else [{"cleared_at": history_cleared}])
        if path == "/rest/v1/sync":
            if method == "GET":
                return self.reply(200, [] if hidden or shared is None else [{"data": shared["data"], "updated_at": shared["updated_at"]}])
            if hidden:
                return self.reply(403, {"code": "42501", "message": "new row violates row-level security policy"})
            if method == "POST":
                if shared is not None:
                    return self.reply(409, {"code": "23505", "message": "duplicate key value"})
            elif method == "PATCH":
                if shared is None or (query.get("updated_at") or "").removeprefix("eq.") != shared["updated_at"]:
                    return self.reply(200, [])
            shared = {"data": body.get("data"), "device": body.get("device"), "updated_at": now()}
            announce({"what": "shared", "at": shared["updated_at"]})
            return self.reply(200 if method == "PATCH" else 201, [{"updated_at": shared["updated_at"]}])
        return self.reply(404, {"message": f"unknown: {method} {path}"})

    # ---- realtime ----

    def websocket(self):
        key = self.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest()).decode()
        self.send_response(101)
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.send_header("Sec-WebSocket-Accept", accept)
        self.end_headers()
        self.close_connection = True
        connection, lock, entry = self.connection, threading.Lock(), None

        def send(message):
            with lock:
                connection.sendall(frame(json.dumps(message)))

        try:
            while True:
                head = self.rfile.read(2)
                if len(head) < 2:
                    break
                opcode, length = head[0] & 0x0F, head[1] & 0x7F
                if length == 126:
                    length = struct.unpack(">H", self.rfile.read(2))[0]
                elif length == 127:
                    length = struct.unpack(">Q", self.rfile.read(8))[0]
                mask = self.rfile.read(4) if head[1] & 0x80 else b"\0\0\0\0"
                data = bytes(byte ^ mask[index % 4] for index, byte in enumerate(self.rfile.read(length)))
                if opcode == 8:
                    break
                if opcode == 9:
                    with lock:
                        connection.sendall(b"\x8a" + bytes([len(data)]) + data)
                    continue
                if opcode != 1:
                    continue
                message = json.loads(data)
                event, topic, ref = message.get("event"), message.get("topic"), message.get("ref")
                if event == "heartbeat":
                    send({"topic": "phoenix", "event": "phx_reply", "payload": {"status": "ok", "response": {}}, "ref": ref})
                elif event == "phx_join":
                    with LOCK:
                        session = tokens.get(message["payload"].get("access_token"))
                        allowed = topic == TOPIC and session is not None and not revoked(session) and message["payload"]["config"].get("private")
                        if allowed:
                            entry = (connection, lock, session)
                            sockets.append(entry)
                    if allowed:
                        send({"topic": topic, "event": "phx_reply", "payload": {"status": "ok", "response": {"postgres_changes": []}}, "ref": ref})
                    else:
                        send({"topic": topic, "event": "phx_reply", "ref": ref,
                              "payload": {"status": "error", "response": {"reason": "Unauthorized: You do not have permissions to read from this Channel topic"}}})
                elif event == "access_token":
                    global tokens_told
                    tokens_told += 1
                    with LOCK:
                        session = tokens.get(message["payload"].get("access_token"))
                        if entry in sockets and session is not None:
                            sockets.remove(entry)
                            entry = (connection, lock, session)
                            sockets.append(entry)
        except (OSError, ValueError):
            pass
        finally:
            with LOCK:
                if entry in sockets:
                    sockets.remove(entry)

    def do_GET(self):
        self.route("GET")

    def do_POST(self):
        self.route("POST")

    def do_PATCH(self):
        self.route("PATCH")

    def do_DELETE(self):
        self.route("DELETE")


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    threading.Thread(target=late_signals, daemon=True).start()
    print(f"sync mock on http://127.0.0.1:{port}", flush=True)
    server.serve_forever()
