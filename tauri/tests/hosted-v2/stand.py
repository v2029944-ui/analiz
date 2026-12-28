"""Control the ephemeral HTTPS fixture over private pipes, never over a network API."""
import datetime as dt
from ipaddress import ip_address
import json
from pathlib import Path
import queue
import subprocess
from threading import Thread
import time

from prepare import ASSET, MANIFEST, BRIDGE, NEXT, digest, insist, sha


def certificates(spki):
    from cryptography import x509
    from cryptography.hazmat.primitives import hashes, serialization as ser
    from cryptography.hazmat.primitives.asymmetric import ec
    from cryptography.x509.oid import NameOID, ExtendedKeyUsageOID
    now = dt.datetime.now(dt.timezone.utc)

    def certificate(subject, issuer, public):
        return (x509.CertificateBuilder().subject_name(subject).issuer_name(issuer)
                .public_key(public).serial_number(x509.random_serial_number())
                .not_valid_before(now - dt.timedelta(minutes=5))
                .not_valid_after(now + dt.timedelta(hours=2)))

    def issue(label):
        ca = ec.generate_private_key(ec.SECP256R1())
        name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Smoke " + label)])
        root = (certificate(name, name, ca.public_key())
                .add_extension(x509.BasicConstraints(ca=True, path_length=0), critical=True)
                .add_extension(x509.KeyUsage(False, False, False, False, False, True, True,
                                             False, False), critical=True)
                .sign(ca, hashes.SHA256()))
        leaf = (certificate(x509.Name([]), name, ser.load_pem_public_key(spki.encode()))
                .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
                .add_extension(x509.SubjectAlternativeName(
                    [x509.IPAddress(ip_address("127.0.0.1"))]), critical=True)
                .add_extension(x509.ExtendedKeyUsage([ExtendedKeyUsageOID.SERVER_AUTH]), False)
                .sign(ca, hashes.SHA256()))
        return root.public_bytes(ser.Encoding.DER), leaf.public_bytes(ser.Encoding.PEM).decode()

    primary, cert = issue("CA")
    _, alien = issue("other CA")
    return primary, cert, alien


class Stand:
    """Keep a cumulative ledger so that inter-phase requests cannot be lost."""
    def __init__(self, temp):
        self.temp = temp
        self.responses = queue.Queue()
        self.cursor = self.failures = 0
        self.proofs = {}
        self.audit = []

    def __enter__(self):
        self.proc = subprocess.Popen(
            ["node", Path(__file__).with_name("feed.cjs").resolve()], cwd=self.temp,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, encoding="utf8", bufsize=1,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        def reader():
            for line in self.proc.stdout:
                self.responses.put(line)
            self.responses.put(None)
        self.reader = Thread(target=reader, daemon=True)
        self.reader.start()
        try:
            hello = self.read()
            self.public = hello["public"]
            self.previous = hello["previousPin"]
            self.ca, cert, alien = certificates(hello["spki"])
            self.origin = self.rpc("listen", cert=cert, alien=alien)["origin"]
            return self
        except BaseException:
            self.close()
            raise

    def close(self):
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=8)
        except (BrokenPipeError, subprocess.TimeoutExpired):
            self.proc.kill()
            self.proc.wait(timeout=8)
        finally:
            self.reader.join(timeout=2)
            self.proc.stdout.close()
        insist(self.proc.returncode == 0, "Loopback server exited with " + str(self.proc.returncode))

    def __exit__(self, *_):
        self.close()

    def read(self):
        line = self.responses.get(timeout=30)
        insist(line is not None, "Loopback server terminated")
        return json.loads(line)

    def rpc(self, op, **fields):
        self.proc.stdin.write(json.dumps(dict(op=op, **fields)) + "\n")
        self.proc.stdin.flush()
        return self.read()

    def bundle(self, number):
        expected = digest(self.temp / f"{number}.bin")
        proof = self.rpc("bundle", number=number, expected=expected)
        insist(proof["sha256"] == expected and proof["version"] == {15: BRIDGE, 16: NEXT}[number]
               and proof["feed"] == self.origin + MANIFEST and proof["oldTrustRejected"] is True
               and proof["pin"] == sha(self.public.encode("ascii")) != self.previous,
               "Synthetic package gate did not verify")
        self.proofs[number] = proof

    def snapshot(self):
        for _ in range(100):
            result = self.rpc("log")
            if not result["pending"]:
                return result
            time.sleep(0.02)
        raise RuntimeError("Request still in flight")

    def quiet(self):
        result = self.snapshot()
        insist((len(result["log"]), result["errors"]) == (self.cursor, self.failures),
               "Unexpected traffic before the next user action")

    def begin(self, name):
        self.quiet()
        self.phase = name
        self.expected = self.rpc("phase", name=name)
        insist((self.expected["offset"], self.expected["errors"]) == (self.cursor, self.failures),
               "Unaccounted traffic during phase change")

    def finish(self):
        result = self.snapshot()
        entries = result["log"][self.cursor:]
        expected = self.expected
        name = self.phase
        tls = name in ("issuer", "asset-issuer")
        if tls and result["errors"] <= self.failures:
            # A TLS alert may reach the server shortly after the client sees the error.
            for _ in range(30):
                time.sleep(0.03)
                result = self.snapshot()
                if result["errors"] > self.failures:
                    break
            entries = result["log"][self.cursor:]
        insist((result["errors"] > self.failures) == tls, "Wrong TLS outcome: " + name)
        paths = [] if name == "issuer" else [MANIFEST]
        if name in ("bytes", "signer", "version", "upgrade"):
            paths.append(ASSET)
        insist([e["path"] for e in entries] == paths, "Unexpected GET sequence: " + name)
        for event in entries:
            key = "binary" if event["path"] == ASSET else "manifest"
            insist(event["phase"] == name and event["finished"] and event["status"] == 200
                   and event["length"] > 0 and event["hash"] == expected[key],
                   "Incomplete or unexpected response: " + name)
            baseline = self.proofs[16]["sha256" if key == "binary" else "manifest"]
            modified = name == "bytes" if key == "binary" else name in ("signer", "version", "address")
            insist((event["hash"] != baseline) == modified, "Wrong challenge: " + name)
        alerts = result["alerts"][self.failures:]
        insist(all(a["phase"] == name and a["code"].endswith("ALERT_UNKNOWN_CA") for a in alerts),
               "Expected a certificate rejection from the TLS peer: " + str(alerts))
        self.audit.append(dict(phase=name, requests=entries, tlsRejected=tls, alerts=alerts))
        self.cursor, self.failures = len(result["log"]), result["errors"]
