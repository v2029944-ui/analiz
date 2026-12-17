"""Loopback-only package for the existing personal WebView2 acceptance."""

from contextlib import contextmanager
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from threading import Event, Thread

PACKAGE_PATH = "/f32-updater-fixture"
PENDING_ERROR = "Завершите или отмените восстановление или переключение личной базы перед обновлением."


@contextmanager
def updater_fixture(*, hold_response=False, redirect_port=None):
    requests = []
    request_started = Event()
    release_response = Event()
    if not hold_response:
        release_response.set()

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, _format, *args):
            pass

        def do_GET(self):
            requests.append(self.path)
            if self.path != PACKAGE_PATH:
                self.send_error(404)
                return
            request_started.set()
            if not release_response.wait(timeout=75):
                self.send_error(504, "Test did not release the updater response")
                return
            if redirect_port is not None:
                self.send_response(302)
                self.send_header(
                    "Location", f"http://127.0.0.1:{redirect_port}{PACKAGE_PATH}"
                )
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            self.send_response(200)
            self.send_header("Content-Length", "4")
            self.end_headers()
            self.wfile.write(b"test")

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield server.server_port, requests, request_started, release_response
        finally:
            release_response.set()
            server.shutdown()
            thread.join(timeout=5)


def updater_resource(page, port):
    rid = page.evaluate(
        'port => window.__TAURI__.core.invoke("smoke_personal_update_resource", {port})',
        port,
    )
    assert type(rid) is int and 0 <= rid < 2**32, rid
    return rid


def start_installer(page, rid, *, timeout=5000):
    page.evaluate(
        """({rid, timeout}) => {
      if (window.smokeUpdaterProbe) throw Error('Updater probe already active');
      const core = window.__TAURI__.core;
      const events = [];
      const onEvent = new core.Channel(event => events.push(event));
      let watchdog;
      const deadline = new Promise((_, reject) => {
        watchdog = setTimeout(() => reject(Error('Updater IPC did not finish')), timeout + 10000);
      });
      window.smokeUpdaterProbe = Promise.race([
        core.invoke('plugin:updater|download_and_install', {rid, onEvent, timeout}),
        deadline
      ]).then(
        () => ({ error: null, events }),
        error => ({ error: String(error), events })
      ).finally(() => clearTimeout(watchdog));
    }""",
        {"rid": rid, "timeout": timeout},
    )


def finish_installer(page):
    return page.evaluate("""async () => {
      if (!window.smokeUpdaterProbe) throw Error('Updater probe has not started');
      try {
        return await window.smokeUpdaterProbe;
      } finally {
        delete window.smokeUpdaterProbe;
      }
    }""")


def invoke_installer(page, rid):
    start_installer(page, rid)
    return finish_installer(page)


def assert_package_received(result):
    events = result["events"]
    assert events and events[0] == {"event": "Started", "data": {"contentLength": 4}}, (
        events
    )
    assert events[-1] == {"event": "Finished"}, events
    assert (
        sum(
            event["data"]["chunkLength"]
            for event in events
            if event["event"] == "Progress"
        )
        == 4
    ), events
