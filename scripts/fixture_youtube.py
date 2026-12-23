#!/usr/bin/env python3
"""A stand-in for the YouTube Data API's search.list and videos.list, for demos
and live checks. It answers with a FIXTURE: three open movies that the Blender
Foundation published on YouTube under a Creative Commons Attribution licence
(Big Buck Bunny, Sintel, Tears of Steel). It is not a recording of the real
API and says so in every answer's `fixture` member.

  fixture_youtube.py [port]     default 18080
"""
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

ITEMS = [
    ("YE7VzlLtp-4", "Big Buck Bunny"),
    ("eRsGyueVLvQ", "Sintel - Open Movie by Blender Foundation"),
    ("R6MlUcmOul8", "Tears of Steel - Blender VFX Open Movie"),
]


class H(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.startswith("/youtube/v3/videos"):
            d = {"items": [{"id": i, "status": {"embeddable": True, "madeForKids": False}} for i, _ in ITEMS]}
        else:
            d = {"items": [{"id": {"kind": "youtube#video", "videoId": i}, "snippet": {"title": t}} for i, t in ITEMS]}
        d["fixture"] = "demo data, not a recorded answer of the live service"
        b = json.dumps(d).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(b)))
        self.end_headers()
        self.wfile.write(b)

    def log_message(self, *a):
        pass


HTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 18080), H).serve_forever()
