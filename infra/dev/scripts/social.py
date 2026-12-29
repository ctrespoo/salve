"""Count loopback lab traffic. Never log paths, headers, exceptions or payloads."""

import collections
import http.client
import http.server
import json
import threading
import time

counts = collections.Counter()
lock = threading.Lock()


class Counter(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def forward(self):
        path = self.path.split("?")[0]
        if path == "/metrics":
            with lock:
                data = json.dumps(counts).encode()
                if self.command == "DELETE":
                    counts.clear()
            self.send_response(200)
            self.end_headers()
            self.wfile.write(data)
            return
        if self.command == "GET" and "/media/download/" in path:
            key = path.rsplit("/", 1)[-1]
            if key in ("salve-invalid", "salve-slow", "salve-oversize", "salve-redirect"):
                self.send_response(302 if key == "salve-redirect" else 200)
                self.send_header("Access-Control-Allow-Origin", "*")
                if key == "salve-redirect":
                    self.send_header("Location", "/metrics")
                # Unknown body length tests the streaming limit too.
                self.end_headers()
                if key == "salve-slow":
                    time.sleep(16)
                self.wfile.write(b"GIF89a" + b"x" * (1048576 if key == "salve-oversize" else 10))
                return
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        headers = {k: v for k, v in self.headers.items()
                   if k.lower() not in ("accept-encoding", "connection", "host")}
        conn = http.client.HTTPConnection("127.0.0.1", 8008, timeout=90)
        try:
            conn.request(self.command, self.path, body, headers)
            response = conn.getresponse()
            data = response.read()
            if path.endswith(("/.well-known/matrix/client", "/login", "/register")):
                # Login can delegate to a different server after discovery.
                data = data.replace(b"http://localhost:18019/", b"http://127.0.0.1:18018/")
            if self.command == "GET" and path.endswith("/capabilities") and response.status == 200:
                result = json.loads(data)
                result["capabilities"]["m.profile_fields"] = {"enabled": False}
                data = json.dumps(result).encode()
            stats = collections.Counter(http=1, sent=len(body), received=len(data))
            if self.command == "GET" and path.endswith("/login") and response.status == 200:
                stats["discovery"] += 1
            if self.command == "PUT" and "/sendToDevice/" in path:
                messages = json.loads(body)["messages"]
                stats.update(send=1, users=len(messages), devices=sum(map(len, messages.values())),
                             encrypted=int("/m.room.encrypted/" in path), send_bytes=len(body))
            for endpoint in ("query", "claim"):
                if self.command == "POST" and path.endswith("/keys/" + endpoint):
                    stats[endpoint] += 1
            if self.command != "OPTIONS" and path.endswith("/sync") and response.status == 200:
                sync = json.loads(data)
                events = sync.get("extensions", sync).get("to_device", {}).get("events", [])
                stats["delivered"] += sum(e.get("type") == "m.room.encrypted" for e in events)
            with lock:
                counts.update(stats)
            self.send_response(response.status)
            for key, value in response.getheaders():
                if key.lower() not in ("content-length", "transfer-encoding", "connection"):
                    self.send_header(key, value)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        finally:
            conn.close()

    do_GET = do_PUT = do_POST = do_DELETE = do_OPTIONS = forward


class Local(http.server.ThreadingHTTPServer):
    request_queue_size = 64

    def handle_error(self, request, address):
        with lock:
            counts["aborted"] += 1


if __name__ == "__main__":
    Local(("0.0.0.0", 8018), Counter).serve_forever()
