#!/usr/bin/env python3
"""Answers like the agent, with invented figures, so that pictures of the app can be shared.

python3 scripts/demo-agent.py 4790 &
MAC_PANEL_URL=http://127.0.0.1:4790 dist/MonitorX.app/Contents/MacOS/MonitorX -lang en -AppleLocale en_US --snapshot <folder>
"""
import datetime, http.server, json, sys, time

GB = 1 << 30
now = time.time()
apps = [("Xcode", 3.4, 38), ("Safari", 2.6, 12), ("Claude Code (CLI)", 1.3, 21), ("Final Cut Pro", 1.1, 6), ("Music", 0.4, 2)]
rows = [{"name": n, "memory": m * GB, "cpu": c, "gpu": 0} for n, m, c in apps]
cores = [62, 48, 41, 33, 27, 22, 30, 18, 12, 9, 6, 4]
mac = {
    "t": now * 1000, "memUsed": 15.6 * GB, "memTotal": 24 * GB, "pressure": "normal", "swapUsed": 0.6 * GB, "cpu": 26, "gpu": 41, "watts": 11.8,
    "top": rows, "topCpu": sorted(rows, key=lambda r: -r["cpu"]), "cores": cores, "coresSystem": [c * 0.3 for c in cores],
    "memory": {"app": 9.8 * GB, "wired": 3.1 * GB, "compressed": 2.7 * GB, "cached": 5 * GB, "swapTotal": 2 * GB},
    "gpuMemory": 1.2 * GB, "rx": 4.2e6, "tx": 380e3, "io": 1e7, "diskTotal": 994e9, "diskFree": 382e9, "cpuTemp": 51, "gpuTemp": 46,
    "battery": {"percent": 82, "charging": False, "plugged": False}, "uptimeSec": 273000, "model": "Apple M4 Pro",
}


def limit(key, percent, hours, used):
    return {"key": key, "source": "live", "percent": percent, "resetsAt": (now + hours * 3600) * 1000,
            "tokens": {"input": 0, "output": 0, "cacheWrite": 0, "cacheRead": 0, "used": used, "left": used * (100 - percent) / percent}}


costs = [12.4, 31.8, 24.1, 8.6, 41.2, 36.5, 19.7]
days = [{"day": str(datetime.date.today() - datetime.timedelta(6 - i)), "cost": c, "tokens": c * 1.6e6} for i, c in enumerate(costs)]
claude = {"plan": "max", "readAt": now * 1000, "stale": False, "setup": None, "days": days, "month": {"cost": 512.3, "tokens": 8.2e8},
          "rows": [limit("five_hour", 38, 2.6, 6.4e7), limit("seven_day", 21, 98, 4.1e8)]}
answers = {
    "/api/health": {"app": "mac-panel", "version": "demo"}, "/api/settings": {"mac": True, "claude": True},
    "/api/mac/now": mac, "/api/claude/usage": claude,
    "/api/mac/traffic": {"today": {"rx": 3.1e9, "tx": 4.2e8}, "month": {"rx": 8.4e10, "tx": 1.1e10}},
}


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        answer = answers.get(self.path.split("?")[0])
        body = json.dumps(answer or {}).encode()
        self.send_response(200 if answer else 404)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


http.server.HTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 4790), Handler).serve_forever()
